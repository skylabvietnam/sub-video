FROM rust:1-slim-bookworm AS build

# cmake and g++ build CTranslate2 (used for translation).
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake g++ make \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY vendor ./vendor

# Build dependencies first, so a change in src/ alone does not recompile CTranslate2.
RUN mkdir src && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked \
    && rm -r src

COPY static ./static
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg libstdc++6 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /app/target/release/jp-video-sub /usr/local/bin/jp-video-sub

ENV JP_VIDEO_SUB_DATA_DIR=/data/web_projects
ENV JP_VIDEO_SUB_MODEL_DIR=/data/models

EXPOSE 8000

CMD ["jp-video-sub", "serve", "--host", "0.0.0.0", "--port", "8000"]
