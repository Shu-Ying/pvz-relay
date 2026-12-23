#!/usr/bin/env python3
"""Parse approved emoji GitHub Issue, sanitize image/GIF to 128x128 PNG spritesheet, and upload."""

import base64
import hashlib
import io
import os
import re
import sys
from urllib.parse import urlparse

import requests
from PIL import Image, ImageOps

Image.MAX_IMAGE_PIXELS = 4096 * 4096

CELL_SIZE = 128
MAX_FRAMES = 16            # 16 * 128 = 2048px，严格兼容 Android GLES 2.0 纹理上限
MAX_SOURCE_FRAMES = 300    # 防恶意 GIF 炸弹
MAX_DURATION_SEC = 4.0     # 超长动图拒绝
MAX_FPS = 15
MAX_DOWNLOAD_BYTES = 5 * 1024 * 1024
MAX_OUTPUT_BYTES = 512 * 1024

ALLOWED_HOSTS = {
    "github.com",
    "user-images.githubusercontent.com",
    "private-user-images.githubusercontent.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
}


def parse_issue_form(body: str) -> dict[str, str]:
    sections: dict[str, str] = {}
    current: str | None = None
    buf: list[str] = []
    for line in body.replace("\r\n", "\n").splitlines():
        if line.startswith("### "):
            if current is not None:
                sections[current] = "\n".join(buf).strip()
            current = line[4:].strip()
            buf = []
        else:
            buf.append(line)
    if current is not None:
        sections[current] = "\n".join(buf).strip()
    return sections


def extract_image_url(text: str) -> str:
    # 兼容 Markdown ![alt](url) 与 GitHub 自动生成的 <img src="url" />
    md_match = re.search(r"!\[[^\]]*\]\((https?://[^\s)]+)\)", text)
    if md_match:
        return md_match.group(1)
    html_match = re.search(r'<img[^>]+src=["\'](https?://[^"\']+)["\']', text, re.IGNORECASE)
    if html_match:
        return html_match.group(1)
    raise ValueError("未在投稿正文中找到有效的图片链接")


def download_image(url: str) -> bytes:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in ALLOWED_HOSTS:
        raise ValueError(f"不允许的图片来源域名: {parsed.hostname}")

    with requests.get(url, stream=True, timeout=15) as resp:
        resp.raise_for_status()
        chunks: list[bytes] = []
        total = 0
        for chunk in resp.iter_content(chunk_size=65536):
            total += len(chunk)
            if total > MAX_DOWNLOAD_BYTES:
                raise ValueError(f"原图超过 {MAX_DOWNLOAD_BYTES // (1024 * 1024)} MB 限制")
            chunks.append(chunk)
        return b"".join(chunks)


def fit_to_cell(frame: Image.Image) -> Image.Image:
    rgba = frame.convert("RGBA")
    w, h = rgba.size
    scale = min(CELL_SIZE / w, CELL_SIZE / h)
    nw, nh = max(1, round(w * scale)), max(1, round(h * scale))
    resized = rgba.resize((nw, nh), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (CELL_SIZE, CELL_SIZE), (0, 0, 0, 0))
    canvas.alpha_composite(resized, ((CELL_SIZE - nw) // 2, (CELL_SIZE - nh) // 2))
    return canvas


def encode_png(img: Image.Image, quantize: bool = False) -> bytes:
    out = img.quantize(colors=256, method=Image.Quantize.FASTOCTREE) if quantize else img
    buf = io.BytesIO()
    out.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def sanitize_image(raw: bytes) -> tuple[bytes, int, int]:
    """返回 (png_bytes, frames, fps)。"""
    with Image.open(io.BytesIO(raw)) as im:
        n_frames = getattr(im, "n_frames", 1)
        if n_frames > MAX_SOURCE_FRAMES:
            raise ValueError(f"动图原始帧数过多 ({n_frames} > {MAX_SOURCE_FRAMES})")

        # 静态图（PNG / JPG / 静态 WebP）
        if n_frames <= 1:
            fixed = ImageOps.exif_transpose(im)
            cell = fit_to_cell(fixed)
            data = encode_png(cell, quantize=False)
            if len(data) > MAX_OUTPUT_BYTES:
                data = encode_png(cell, quantize=True)
            return data, 1, 0

        # 动图（GIF / 动态 WebP）：按时间轴均匀抽帧并拼为横向雪碧图
        frames_rgba: list[Image.Image] = []
        durations_ms: list[int] = []
        for idx in range(n_frames):
            im.seek(idx)
            dur = int(im.info.get("duration", 100) or 100)
            durations_ms.append(max(20, dur))
            frames_rgba.append(fit_to_cell(im))

        total_ms = sum(durations_ms)
        total_sec = total_ms / 1000.0
        if total_sec > MAX_DURATION_SEC:
            raise ValueError(f"动图时长 {total_sec:.1f}s 超过 {MAX_DURATION_SEC:.1f}s 上限，请裁剪后重新提交")

        if len(frames_rgba) <= MAX_FRAMES:
            selected = frames_rgba
        else:
            # 按时间轴均匀抽取 MAX_FRAMES 帧，避免变慢动作
            timestamps: list[float] = []
            acc = 0.0
            for d in durations_ms:
                timestamps.append(acc)
                acc += d
            selected = []
            for k in range(MAX_FRAMES):
                target_t = (k / MAX_FRAMES) * total_ms
                best_i = 0
                for i, t in enumerate(timestamps):
                    if t <= target_t:
                        best_i = i
                    else:
                        break
                selected.append(frames_rgba[best_i])

        frame_count = len(selected)
        fps = max(1, min(MAX_FPS, round(frame_count / max(total_sec, 0.1))))

        sheet = Image.new("RGBA", (CELL_SIZE * frame_count, CELL_SIZE), (0, 0, 0, 0))
        for i, fr in enumerate(selected):
            sheet.alpha_composite(fr, (i * CELL_SIZE, 0))

        # 动图雪碧图默认做 256 色透明量化以控制带宽与体积
        data = encode_png(sheet, quantize=True)
        if len(data) > MAX_OUTPUT_BYTES:
            raise ValueError(f"压缩后雪碧图仍为 {len(data) // 1024} KB，超过 {MAX_OUTPUT_BYTES // 1024} KB 限制")
        return data, frame_count, fps


def main() -> None:
    body = os.environ.get("ISSUE_BODY", "")
    author = os.environ.get("ISSUE_AUTHOR", "community").strip() or "community"
    upload_url = os.environ["EMOJI_UPLOAD_URL"].strip()
    token = os.environ.get("EMOJI_UPLOAD_TOKEN", "").strip()
    if not token:
        raise ValueError("未配置 EMOJI_UPLOAD_TOKEN")

    fields = parse_issue_form(body)
    emoji_id = fields.get("表情英文 ID", "").strip()
    label = fields.get("中文名称", "").strip()
    category = fields.get("表情分类", "").strip()
    image_field = fields.get("上传表情图片", "")

    if not re.fullmatch(r"[a-z0-9_]{1,32}", emoji_id):
        raise ValueError(f"非法 emoji_id: {emoji_id!r}（仅允许小写字母、数字、下划线，1~32 字符）")
    if not (1 <= len(label) <= 12) or any(ord(c) < 32 for c in label):
        raise ValueError(f"非法中文名称: {label!r}")
    if category not in {"tactical", "emotion"}:
        raise ValueError(f"非法分类: {category!r}")

    img_url = extract_image_url(image_field)
    print(f"Downloading image for {emoji_id} ({label}) ...")
    raw = download_image(img_url)
    png_bytes, frames, fps = sanitize_image(raw)
    short_hash = hashlib.sha256(png_bytes).hexdigest()[:12]

    print(f"Sanitized: {len(png_bytes)} bytes, frames={frames}, fps={fps}, hash={short_hash}")

    payload = {
        "id": emoji_id,
        "label": label,
        "category": category,
        "frames": frames,
        "fps": fps,
        "hash": short_hash,
        "submitter": author,
        "overwrite": False,
        "png_base64": base64.b64encode(png_bytes).decode("ascii"),
    }
    resp = requests.post(
        upload_url,
        json=payload,
        headers={"Authorization": f"Bearer {token}"},
        timeout=20,
    )
    if resp.status_code >= 400:
        raise RuntimeError(f"上传入口机失败 HTTP {resp.status_code}: {resp.text}")
    print(f"Upload success: {resp.text}")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        sys.exit(1)