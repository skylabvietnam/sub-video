# jp-video-sub

Công cụ tự động tạo phụ đề (`.srt`) cho video tiếng Nhật: trích xuất audio bằng `ffmpeg` rồi transcribe bằng `faster-whisper`.

## Yêu cầu

- Python >= 3.12
- [ffmpeg](https://ffmpeg.org/) đã cài trên máy (`brew install ffmpeg`)
- Poetry (hoặc dùng venv có sẵn trong repo)

## Cài đặt

```bash
poetry install
```

Hoặc dùng venv có sẵn:

```bash
source venv/bin/activate
pip install -e .
```

## Cách dùng

Chạy với một file video cụ thể:

```bash
python -m jp_video_sub.main video/a.mp4
```

Hoặc không truyền tham số, script sẽ tự tìm video trong thư mục gốc project hoặc thư mục `video/` (yêu cầu **đúng 1 file video** trong đó):

```bash
python -m jp_video_sub.main
```

Lưu ý: video phải có audio stream, nếu không script sẽ báo lỗi và dừng.

Kết quả: file phụ đề `.srt` được tạo cùng thư mục với video (ví dụ `video/a.mp4` → `video/a.srt`).

### Ví dụ output

```text
🎬 Video: video/a.mp4
✅ Done → video/a.srt
```

## Cấu hình

Các tham số có thể chỉnh trong [src/jp_video_sub/main.py](src/jp_video_sub/main.py):

| Biến           | Mặc định | Ý nghĩa                                                                                          |
| -------------- | -------- | ------------------------------------------------------------------------------------------------ |
| `MODEL_SIZE`   | `medium` | Kích thước model whisper (`tiny`, `base`, `small`, `medium`, `large-v3`...). Model nhỏ hơn chạy nhanh hơn nhưng kém chính xác hơn. |
| `DEVICE`       | `cpu`    | Thiết bị chạy model (`cpu` hoặc `cuda` nếu có GPU).                                                |
| `COMPUTE_TYPE` | `int8`   | Kiểu tính toán, ảnh hưởng tốc độ/độ chính xác.                                                     |
| `LANGUAGE`     | `ja`     | Ngôn ngữ audio để transcribe.                                                                      |

## Lưu ý

- Nếu có nhiều hơn 1 file video trong thư mục, script sẽ báo lỗi — chỉ giữ lại 1 file.
- Model `medium` chạy trên CPU có thể mất vài phút tùy độ dài video.
- File `audio.wav` tạm được tạo ra trong quá trình xử lý, có thể xóa sau khi chạy xong.
# sub-video
# sub-video
