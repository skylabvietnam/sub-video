# jp-video-sub

Creates Japanese subtitles (`.srt` and `.txt`) for videos. Speech recognition uses [tinyasr](https://github.com/dkaraush/tinyasr) and runs on the CPU.

## Setup (macOS)

```bash
./start-mac.sh --setup
```

The script installs what is missing (Homebrew, ffmpeg, cmake, Rust) and builds the app. You only need to run it once.

## Usage

1. Put **one** video in the `video/` folder (`.mp4`, `.mkv`, `.avi`, `.mov`, `.webm` or `.m4a`).
2. Run:

   ```bash
   ./start-mac.sh
   ```

3. Find the results in `video/` under the same name: `.srt` has the timed subtitles, `.txt` has the text only.

For another video, move the old file out of `video/`, or pass the file you want:

```bash
./start-mac.sh video/a.mp4
```

The first run needs an internet connection to download the model (41 MB).
