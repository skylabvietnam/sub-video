FROM python:3.12-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY pyproject.toml poetry.lock README.md ./
COPY src ./src

RUN pip install --no-cache-dir .

ENV JP_VIDEO_SUB_DATA_DIR=/data/web_projects
ENV HF_HOME=/data/hf-cache

EXPOSE 8000

CMD ["uvicorn", "jp_video_sub.web:app", "--host", "0.0.0.0", "--port", "8000", "--app-dir", "src"]
