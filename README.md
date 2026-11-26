# VideoShare

A self-hosted video sharing site built in Rust (Axum + PostgreSQL + MinIO/S3 + FFmpeg),
inspired by the feature set of SibSoft's XVideoSharing script. Playback uses Video.js
with adaptive HLS streaming.

## Features (MVP)

- Accounts: register / log in / log out (JWT session cookie, Argon2 password hashing)
- Upload: multipart upload, background transcoding to MP4 + adaptive HLS (480p/720p)
- Playback: Video.js player with HLS adaptive streaming, poster thumbnails, download link
- Browsing: home feed, categories, search
- Engagement: likes/dislikes, comments, view counts
- Embedding: per-video `<iframe>` embed code + standalone `/embed/:id` player page
- Accounts dashboard: your videos, processing status, storage used, delete
- Admin panel: site stats, manage/delete any video, ban/promote users

## Prerequisites (none of these are installed on this machine yet)

1. **Rust** — https://rustup.rs (installs `cargo`/`rustc`)
2. **Docker Desktop** — https://www.docker.com/products/docker-desktop/ (runs Postgres + MinIO)
3. **FFmpeg** (with `ffmpeg` and `ffprobe` on PATH) — https://www.gyan.dev/ffmpeg/builds/
   (Windows builds; unzip and add the `bin` folder to your PATH)

Verify after installing:

```bash
cargo --version
docker --version
ffmpeg -version
```

## Setup

1. Start Postgres + MinIO:

```bash
docker compose up -d
```

2. Create your env file:

```bash
cp .env.example .env
```

The defaults in `.env.example` already match `docker-compose.yml`, so you shouldn't
need to change anything for local dev. In particular, generate a real random value
for `JWT_SECRET` before deploying anywhere besides your own machine.

3. Run the server (this also runs DB migrations automatically on startup and creates
   the MinIO bucket with a public-read policy):

```bash
cargo run
```

4. Open http://localhost:8080, register an account, and upload a video.

   To make your account an admin (there's no first-admin UI yet), run:

```bash
docker exec -it video-sharing-project-postgres-1 psql -U videoshare -d videoshare -c "UPDATE users SET role='admin' WHERE email='you@example.com';"
```

   (container name may differ — check with `docker ps`)

5. MinIO's web console is at http://localhost:9001 (login `videoshare` / `videoshare123`)
   if you want to browse uploaded objects directly.

## Notes / known limitations (things SibSoft's commercial product has that this doesn't, yet)

- Single-server encoding only (no distributed transcoding farm)
- No premium accounts, coupons, or affiliate program
- No multi-language UI
- No public developer API
- Views counter increments on every page load (no dedup/anti-abuse)
- Storage is public-read in MinIO for simplicity — no signed URLs / private buckets yet

These are all reasonable follow-ups once the core flow (upload → transcode → watch →
comment → admin moderate) is working end-to-end for you.
