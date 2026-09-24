import os

import ffmpeg
from faster_whisper import WhisperModel

MODEL_SIZE = os.environ.get("JP_VIDEO_SUB_MODEL_SIZE", "small")
DEVICE = os.environ.get("JP_VIDEO_SUB_DEVICE", "cpu")
COMPUTE_TYPE = os.environ.get("JP_VIDEO_SUB_COMPUTE_TYPE", "int8")
LANGUAGE = os.environ.get("JP_VIDEO_SUB_LANGUAGE", "ja")

_model = None


def get_model():
    global _model
    if _model is None:
        _model = WhisperModel(MODEL_SIZE, device=DEVICE, compute_type=COMPUTE_TYPE)
    return _model


def check_has_audio(video_path):
    """Check if video file has audio stream"""
    probe = ffmpeg.probe(video_path)
    audio_streams = [
        stream for stream in probe["streams"]
        if stream.get("codec_type") == "audio"
    ]
    return len(audio_streams) > 0


def extract_audio(video_path, audio_path):
    if not check_has_audio(video_path):
        raise RuntimeError("Video không có audio stream. Không thể tạo subtitle.")

    try:
        ffmpeg.input(video_path).output(
            audio_path,
            ac=1,
            ar=16000
        ).overwrite_output().run(quiet=True)
    except ffmpeg.Error as e:
        detail = e.stderr.decode() if e.stderr else str(e)
        raise RuntimeError(f"Lỗi ffmpeg: {detail}") from e


def format_time(seconds):
    h = int(seconds // 3600)
    m = int((seconds % 3600) // 60)
    s = int(seconds % 60)
    ms = int((seconds - int(seconds)) * 1000)
    return f"{h:02}:{m:02}:{s:02},{ms:03}"


def transcribe(audio_path, srt_path, txt_path, on_progress=None):
    """Transcribe audio to .srt + .txt. on_progress(percent, text) is called after each segment."""
    model = get_model()
    segments, info = model.transcribe(audio_path, language=LANGUAGE)
    total_duration = info.duration if info else None

    with open(srt_path, "w", encoding="utf-8") as srt_f, \
         open(txt_path, "w", encoding="utf-8") as txt_f:
        for i, seg in enumerate(segments, 1):
            text = seg.text.strip()
            srt_f.write(f"{i}\n")
            srt_f.write(f"{format_time(seg.start)} --> {format_time(seg.end)}\n")
            srt_f.write(text + "\n\n")
            txt_f.write(text + "\n")

            if on_progress and total_duration:
                percent = min(seg.end / total_duration * 100, 100)
                on_progress(percent, text)

    if on_progress:
        on_progress(100, None)
