# jp-video-sub

Công cụ tự động tạo phụ đề tiếng Nhật cho video: trích xuất audio bằng `ffmpeg` rồi transcribe bằng `faster-whisper`, xuất ra file `.srt` (phụ đề có timestamp) và `.txt` (tổng hợp toàn bộ lời thoại).

Có 2 cách dùng: **CLI** (chạy 1 video từ command line) hoặc **Web UI** (upload nhiều video, theo dõi tiến trình, quản lý theo dự án).

## Yêu cầu

- Python >= 3.12
- [ffmpeg](https://ffmpeg.org/) đã cài trên máy (`brew install ffmpeg` trên macOS, `apt install ffmpeg` trên Ubuntu)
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

---

## 1. Dùng qua CLI

Chạy với một file video cụ thể:

```bash
python -m jp_video_sub.main video/a.mp4
```

Hoặc không truyền tham số, script sẽ tự tìm video trong thư mục gốc project hoặc thư mục `video/` (yêu cầu **đúng 1 file video** trong đó):

```bash
python -m jp_video_sub.main
```

Lưu ý: video phải có audio stream, nếu không script sẽ báo lỗi và dừng.

Kết quả: file `video/a.srt` (phụ đề kèm timestamp) và `video/a.txt` (chỉ lời thoại, mỗi câu một dòng), tạo cùng thư mục với video gốc. Audio tạm tách ra được lưu ở thư mục `audio/` (có thể xóa sau khi chạy xong).

### Ví dụ output

```text
🎬 Video: video/a.mp4
🔊 Đang tách audio từ video...
✅ Tách audio xong (1.5s)
🧠 Đang tải model 'small' (cpu/int8)...
✅ Model sẵn sàng (1.4s)
📝 Đang nhận dạng giọng nói...
  (12.0% | 3.2s) おはようございます
  ...
✅ Nhận dạng xong (45.0s)
✅ Done → video/a.srt
✅ Done → video/a.txt
```

---

## 2. Dùng qua Web UI

Chạy server để upload video qua trình duyệt, theo dõi % xử lý, hủy job đang chạy, và tải kết quả về.

### Chạy local

```bash
source venv/bin/activate
python -m uvicorn jp_video_sub.web:app --host 127.0.0.1 --port 8000 --app-dir src
```

Mở `http://127.0.0.1:8000`.

Giao diện tổ chức theo **dự án**: tạo 1 dự án, sau đó upload nhiều video vào dự án đó. Mỗi video là 1 job riêng, có thanh tiến trình %, nút hủy (khi đang chờ/đang xử lý), và nút tải `.srt`/`.txt` khi xong.

**Video và kết quả tự động bị xóa sau 24 giờ** (chỉnh bằng `JP_VIDEO_SUB_RETENTION_HOURS`, xem bảng biến môi trường bên dưới).

### Chạy bằng Docker

```bash
docker compose up -d --build
```

Mở `http://127.0.0.1:8000` (mặc định compose chỉ bind vào `127.0.0.1`, xem phần Nginx bên dưới nếu cần public ra ngoài).

> **Lưu ý khi deploy lên server khác kiến trúc CPU** (ví dụ build trên Mac Apple Silicon rồi chạy trên Ubuntu x86_64): image Docker build ra gắn với kiến trúc của máy build (arm64 ≠ amd64). Nên **clone code và build trực tiếp trên server đích** thay vì copy image giữa các máy khác kiến trúc.

### Nginx reverse proxy

Nếu muốn expose ra ngoài qua 1 port riêng (ví dụ 2999) thay vì lộ thẳng port 8000, dùng config mẫu ở [deploy/nginx.conf](deploy/nginx.conf):

```bash
sudo apt install -y nginx
sudo cp deploy/nginx.conf /etc/nginx/sites-available/jp-video-sub
sudo ln -s /etc/nginx/sites-available/jp-video-sub /etc/nginx/sites-enabled/jp-video-sub
sudo nginx -t
sudo systemctl reload nginx
sudo ufw allow 2999/tcp
```

Truy cập qua `http://<ip-server>:2999`.

---

## Cấu hình (biến môi trường)

| Biến                             | Mặc định       | Ý nghĩa                                                                                     |
| -------------------------------- | -------------- | -------------------------------------------------------------------------------------------- |
| `JP_VIDEO_SUB_MODEL_SIZE`        | `small`        | Kích thước model whisper (`tiny`, `base`, `small`, `medium`, `large-v3`...). Model nhỏ hơn chạy nhanh hơn nhưng kém chính xác hơn. |
| `JP_VIDEO_SUB_DEVICE`            | `cpu`          | Thiết bị chạy model (`cpu` hoặc `cuda` nếu có GPU).                                            |
| `JP_VIDEO_SUB_COMPUTE_TYPE`      | `int8`         | Kiểu tính toán, ảnh hưởng tốc độ/độ chính xác.                                                 |
| `JP_VIDEO_SUB_LANGUAGE`          | `ja`           | Ngôn ngữ audio để transcribe.                                                                  |
| `JP_VIDEO_SUB_WORKERS`           | `2`            | Số video được xử lý đồng thời (web). Whisper chạy CPU nặng, tăng số này cần nhiều core hơn.    |
| `JP_VIDEO_SUB_RETENTION_HOURS`   | `24`           | Số giờ giữ video/kết quả trước khi tự động xóa (web).                                          |
| `JP_VIDEO_SUB_DATA_DIR`          | `./web_projects` | Thư mục lưu dữ liệu web (project/job files + SQLite DB).                                     |
| `HF_HOME`                        | mặc định của HF | Thư mục cache model Whisper tải từ Hugging Face Hub.                                          |

Đặt trong `docker-compose.yml` (mục `environment:`) khi chạy bằng Docker.

## Lưu ý

- Nếu chạy CLI mà có nhiều hơn 1 file video trong thư mục, script sẽ báo lỗi — chỉ giữ lại 1 file.
- Model `small` chạy trên CPU vẫn có thể mất vài chục giây đến vài phút tùy độ dài video; đổi sang `medium`/`large-v3` để chính xác hơn nhưng chậm hơn nhiều.
- Lần chạy đầu tiên sẽ tự tải model Whisper từ Hugging Face Hub (vài trăm MB đến vài GB tùy `MODEL_SIZE`) — các lần sau dùng cache, không tải lại.
