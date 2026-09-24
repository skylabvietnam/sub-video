import ffmpeg
from faster_whisper import WhisperModel
import os
import sys
import time

VIDEO_EXTENSIONS = (".mp4", ".mkv", ".avi", ".mov", ".webm")

MODEL_SIZE = "small"
DEVICE = "cpu"
COMPUTE_TYPE = "int8"
LANGUAGE = "ja"

AUDIO_PATH = "audio.wav"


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


def check_has_audio(video_path):
    """Check if video file has audio stream"""
    try:
        probe = ffmpeg.probe(video_path)
        audio_streams = [
            stream for stream in probe['streams']
            if stream.get('codec_type') == 'audio'
        ]
        return len(audio_streams) > 0
    except Exception as e:
        print(f"❌ Không thể kiểm tra video: {e}")
        return False


def extract_audio(video_path, audio_path):
    # Convert to absolute path
    video_path = os.path.abspath(video_path)
    if not os.path.exists(video_path):
        print(f"❌ File video không tồn tại: {video_path}")
        sys.exit(1)
    
    # Check if video has audio stream
    if not check_has_audio(video_path):
        print("❌ Video không có audio stream. Không thể tạo subtitle.")
        sys.exit(1)
    
    print("🔊 Đang tách audio từ video...", flush=True)
    t0 = time.time()
    try:
        ffmpeg.input(video_path).output(
            audio_path,
            ac=1,
            ar=16000
        ).overwrite_output().run(quiet=True)
    except ffmpeg.Error as e:
        print(f"❌ Lỗi ffmpeg:")
        if e.stderr:
            print(e.stderr.decode())
        else:
            print(str(e))
        sys.exit(1)
    print(f"✅ Tách audio xong ({time.time() - t0:.1f}s)", flush=True)


def format_time(seconds):
    h = int(seconds // 3600)
    m = int((seconds % 3600) // 60)
    s = int(seconds % 60)
    ms = int((seconds - int(seconds)) * 1000)
    return f"{h:02}:{m:02}:{s:02},{ms:03}"


def transcribe_to_srt(audio_path, srt_path, txt_path):
    print(f"🧠 Đang tải model '{MODEL_SIZE}' ({DEVICE}/{COMPUTE_TYPE})...", flush=True)
    t0 = time.time()
    model = WhisperModel(
        MODEL_SIZE,
        device=DEVICE,
        compute_type=COMPUTE_TYPE
    )
    print(f"✅ Model sẵn sàng ({time.time() - t0:.1f}s)", flush=True)

    print("📝 Đang nhận dạng giọng nói...", flush=True)
    t0 = time.time()
    segments, info = model.transcribe(
        audio_path,
        language=LANGUAGE
    )
    total_duration = info.duration if info else None

    with open(srt_path, "w", encoding="utf-8") as srt_f, \
         open(txt_path, "w", encoding="utf-8") as txt_f:
        for i, seg in enumerate(segments, 1):
            text = seg.text.strip()
            srt_f.write(f"{i}\n")
            srt_f.write(f"{format_time(seg.start)} --> {format_time(seg.end)}\n")
            srt_f.write(text + "\n\n")
            txt_f.write(text + "\n")

            elapsed = time.time() - t0
            if total_duration:
                percent = min(seg.end / total_duration * 100, 100)
                print(
                    f"  [{format_time(seg.start)} → {format_time(seg.end)}] "
                    f"({percent:.1f}% | {elapsed:.1f}s) {text}",
                    flush=True
                )
            else:
                print(
                    f"  [{format_time(seg.start)} → {format_time(seg.end)}] "
                    f"({elapsed:.1f}s) {text}",
                    flush=True
                )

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

    print(f"🎬 Video: {video}")
    extract_audio(video, AUDIO_PATH)
    transcribe_to_srt(AUDIO_PATH, output_srt, output_txt)

    print(f"✅ Done → {output_srt}")
    print(f"✅ Done → {output_txt}")


if __name__ == "__main__":
    main()
