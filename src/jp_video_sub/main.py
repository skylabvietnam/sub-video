import os
import sys
import time

from . import core

VIDEO_EXTENSIONS = (".mp4", ".mkv", ".avi", ".mov", ".webm")

AUDIO_DIR = "audio"


def find_video_file():
    # Check current directory first
    videos = [
        f for f in os.listdir(".")
        if f.lower().endswith(VIDEO_EXTENSIONS)
    ]

    # If not found, check video/ directory
    if len(videos) == 0 and os.path.exists("video"):
        videos = [
            os.path.join("video", f) for f in os.listdir("video")
            if f.lower().endswith(VIDEO_EXTENSIONS)
        ]

    if len(videos) == 0:
        print("❌ Không tìm thấy file video")
        sys.exit(1)

    if len(videos) > 1:
        print("❌ Có nhiều hơn 1 file video:")
        for v in videos:
            print(" -", v)
        sys.exit(1)

    return videos[0]


def extract_audio(video_path, audio_path):
    video_path = os.path.abspath(video_path)
    if not os.path.exists(video_path):
        print(f"❌ File video không tồn tại: {video_path}")
        sys.exit(1)

    print("🔊 Đang tách audio từ video...", flush=True)
    t0 = time.time()
    try:
        core.extract_audio(video_path, audio_path)
    except RuntimeError as e:
        print(f"❌ {e}")
        sys.exit(1)
    print(f"✅ Tách audio xong ({time.time() - t0:.1f}s)", flush=True)


def transcribe_to_srt(audio_path, srt_path, txt_path):
    print(f"🧠 Đang tải model '{core.MODEL_SIZE}' ({core.DEVICE}/{core.COMPUTE_TYPE})...", flush=True)
    t0 = time.time()
    core.get_model()
    print(f"✅ Model sẵn sàng ({time.time() - t0:.1f}s)", flush=True)

    print("📝 Đang nhận dạng giọng nói...", flush=True)
    t0 = time.time()

    def on_progress(percent, text):
        elapsed = time.time() - t0
        if text is not None:
            print(f"  ({percent:.1f}% | {elapsed:.1f}s) {text}", flush=True)

    core.transcribe(audio_path, srt_path, txt_path, on_progress=on_progress)
    print(f"✅ Nhận dạng xong ({time.time() - t0:.1f}s)", flush=True)


def main():
    if len(sys.argv) > 1:
        video = sys.argv[1]
        if not os.path.exists(video):
            print(f"❌ File video không tồn tại: {video}")
            sys.exit(1)
    else:
        video = find_video_file()

    video_dir = os.path.dirname(video) if os.path.dirname(video) else "."
    video_basename = os.path.basename(video)
    base = os.path.splitext(video_basename)[0]
    output_srt = os.path.join(video_dir, base + ".srt")
    output_txt = os.path.join(video_dir, base + ".txt")

    os.makedirs(AUDIO_DIR, exist_ok=True)
    audio_path = os.path.join(AUDIO_DIR, base + ".wav")

    print(f"🎬 Video: {video}")
    extract_audio(video, audio_path)
    transcribe_to_srt(audio_path, output_srt, output_txt)

    print(f"✅ Done → {output_srt}")
    print(f"✅ Done → {output_txt}")


if __name__ == "__main__":
    main()
