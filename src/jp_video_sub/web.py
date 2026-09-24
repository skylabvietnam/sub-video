import os
import shutil
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta

from fastapi import FastAPI, File, HTTPException, UploadFile
from fastapi.responses import FileResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel

from . import core, db

BASE_DIR = os.environ.get(
    "JP_VIDEO_SUB_DATA_DIR",
    os.path.join(os.getcwd(), "web_projects"),
)
STATIC_DIR = os.path.join(os.path.dirname(__file__), "static")

# Số video được xử lý ĐỒNG THỜI. Whisper chạy CPU rất nặng, nếu để không giới hạn
# thì nhiều người upload cùng lúc sẽ tranh CPU làm mọi job đều chậm lại.
# Job vượt quá số này sẽ tự xếp hàng chờ (giữ nguyên trạng thái "queued").
MAX_CONCURRENT_JOBS = int(os.environ.get("JP_VIDEO_SUB_WORKERS", "2"))

# Video gốc + kết quả (.srt/.txt) tự động bị xóa sau chừng này giờ để tránh đầy đĩa.
RETENTION_HOURS = int(os.environ.get("JP_VIDEO_SUB_RETENTION_HOURS", "24"))
CLEANUP_INTERVAL_SECONDS = 30 * 60

os.makedirs(BASE_DIR, exist_ok=True)
db.init(BASE_DIR)

_executor = ThreadPoolExecutor(max_workers=MAX_CONCURRENT_JOBS)

# Theo dõi job đang chạy để có thể hủy: cờ hủy (job tự kiểm tra giữa các bước)
# và Future (để hủy thẳng nếu job chưa kịp bắt đầu chạy).
_registry_lock = threading.Lock()
_cancel_events = {}
_futures = {}


class JobCancelled(Exception):
    pass


app = FastAPI(title="JP Video Sub")


class CreateProjectBody(BaseModel):
    name: str


# --- path helpers (video/audio/output files still live on disk) -------------

def project_dir(project_id):
    return os.path.join(BASE_DIR, project_id)


def job_dir(project_id, job_id):
    return os.path.join(project_dir(project_id), "jobs", job_id)


def require_project(project_id):
    project = db.get_project(project_id)
    if not project:
        raise HTTPException(404, "Không tìm thấy dự án")
    return project


# --- background job processing ----------------------------------------------

def process_job(project_id, job_id, video_path):
    jdir = job_dir(project_id, job_id)
    cancel_event = _cancel_events.get(job_id)

    def check_cancelled():
        if cancel_event and cancel_event.is_set():
            raise JobCancelled()

    try:
        check_cancelled()
        db.update_job(job_id, status="extracting", percent=0, message="Đang tách audio...")
        audio_path = os.path.join(jdir, "audio.wav")
        core.extract_audio(video_path, audio_path)

        check_cancelled()
        db.update_job(job_id, status="transcribing", percent=0, message="Đang tải model...")
        core.get_model()

        check_cancelled()
        srt_path = os.path.join(jdir, "output.srt")
        txt_path = os.path.join(jdir, "output.txt")

        db.update_job(job_id, message="Đang nhận dạng giọng nói...")

        def on_progress(percent, text):
            check_cancelled()
            db.update_job(job_id, percent=round(percent, 1), message=text or "Đang xử lý...")

        core.transcribe(audio_path, srt_path, txt_path, on_progress=on_progress)
        db.update_job(job_id, status="done", percent=100, message="Hoàn thành")
    except JobCancelled:
        db.update_job(job_id, status="cancelled", message="Đã hủy")
    except Exception as e:
        db.update_job(job_id, status="error", message=str(e))
    finally:
        audio_path = os.path.join(jdir, "audio.wav")
        if os.path.exists(audio_path):
            os.remove(audio_path)
        with _registry_lock:
            _cancel_events.pop(job_id, None)
            _futures.pop(job_id, None)


# --- projects -----------------------------------------------------------------

@app.post("/api/projects")
def create_project(body: CreateProjectBody):
    name = body.name.strip()
    if not name:
        raise HTTPException(400, "Tên dự án không được để trống")

    project_id = uuid.uuid4().hex[:12]
    os.makedirs(os.path.join(project_dir(project_id), "jobs"), exist_ok=True)
    db.create_project(project_id, name, datetime.now().isoformat())

    return db.get_project(project_id)


@app.get("/api/projects")
def list_projects():
    return db.list_projects()


@app.get("/api/projects/{project_id}")
def get_project(project_id: str):
    return require_project(project_id)


# --- videos (jobs) within a project --------------------------------------------

@app.post("/api/projects/{project_id}/videos")
async def create_video_job(project_id: str, file: UploadFile = File(...)):
    require_project(project_id)

    job_id = uuid.uuid4().hex[:12]
    jdir = job_dir(project_id, job_id)
    os.makedirs(jdir, exist_ok=True)

    ext = os.path.splitext(file.filename or "")[1] or ".mp4"
    video_path = os.path.join(jdir, "input" + ext)
    with open(video_path, "wb") as f:
        shutil.copyfileobj(file.file, f)
    await file.close()

    db.create_job(
        job_id,
        project_id,
        name=file.filename or "video",
        status="queued",
        percent=0,
        message="Đang chờ xử lý...",
        created_at=datetime.now().isoformat(),
    )

    with _registry_lock:
        _cancel_events[job_id] = threading.Event()
        _futures[job_id] = _executor.submit(process_job, project_id, job_id, video_path)

    return db.get_job(job_id)


@app.get("/api/projects/{project_id}/videos")
def list_video_jobs(project_id: str):
    require_project(project_id)
    return db.list_jobs(project_id)


@app.get("/api/projects/{project_id}/videos/{job_id}")
def get_video_job(project_id: str, job_id: str):
    job = db.get_job(job_id)
    if not job or job["project_id"] != project_id:
        raise HTTPException(404, "Không tìm thấy video")
    return job


@app.post("/api/projects/{project_id}/videos/{job_id}/cancel")
def cancel_job(project_id: str, job_id: str):
    job = db.get_job(job_id)
    if not job or job["project_id"] != project_id:
        raise HTTPException(404, "Không tìm thấy video")

    if job["status"] in ("done", "error", "cancelled"):
        raise HTTPException(400, "Video đã xong, không thể hủy")

    with _registry_lock:
        future = _futures.get(job_id)
        cancel_event = _cancel_events.get(job_id)

    if cancel_event:
        cancel_event.set()

    if future and future.cancel():
        # Job chưa kịp chạy (vẫn đang xếp hàng) -> hủy được ngay lập tức.
        db.update_job(job_id, status="cancelled", message="Đã hủy")
    elif job["status"] != "cancelling":
        # Job đang chạy -> chờ nó tự dừng ở điểm kiểm tra gần nhất.
        db.update_job(job_id, status="cancelling", message="Đang hủy...")

    return db.get_job(job_id)


@app.get("/api/projects/{project_id}/videos/{job_id}/download/{kind}")
def download(project_id: str, job_id: str, kind: str):
    if kind not in ("srt", "txt"):
        raise HTTPException(400, "Loại file không hợp lệ")

    job = db.get_job(job_id)
    if not job or job["project_id"] != project_id:
        raise HTTPException(404, "Không tìm thấy video")

    path = os.path.join(job_dir(project_id, job_id), f"output.{kind}")
    if not os.path.exists(path):
        raise HTTPException(404, "File chưa sẵn sàng")

    base_name = os.path.splitext(job.get("name", "output"))[0]
    return FileResponse(path, filename=f"{base_name}.{kind}")


def cleanup_expired_jobs():
    cutoff = datetime.now() - timedelta(hours=RETENTION_HOURS)
    for job in db.list_all_jobs():
        try:
            created = datetime.fromisoformat(job["created_at"])
        except (TypeError, ValueError):
            continue
        if created < cutoff:
            shutil.rmtree(job_dir(job["project_id"], job["id"]), ignore_errors=True)
            db.delete_job(job["id"])


def _cleanup_loop():
    while True:
        try:
            cleanup_expired_jobs()
        except Exception:
            pass
        time.sleep(CLEANUP_INTERVAL_SECONDS)


threading.Thread(target=_cleanup_loop, daemon=True).start()

app.mount("/", StaticFiles(directory=STATIC_DIR, html=True), name="static")
