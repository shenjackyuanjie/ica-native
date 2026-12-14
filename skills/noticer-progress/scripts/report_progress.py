#!/usr/bin/env python3
"""通过 CPUI 进程内 Noticer 服务发送进度、图片，并可提问等待回复。"""

from __future__ import annotations

import argparse
import base64
import binascii
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from dataclasses import dataclass
from http.client import HTTPConnection, HTTPException, HTTPSConnection
from pathlib import Path
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlsplit, urlunsplit
from urllib.request import Request, urlopen

try:
    import tomllib
except ModuleNotFoundError as exc:  # pragma: no cover - Python < 3.11
    raise SystemExit("report_progress.py 需要 Python 3.11 或更高版本") from exc


if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")


DEFAULT_RENDER_BIN = Path(
    r"D:\githubs\deepseek\web_craw\target\release\render-md.exe"
)
DEFAULT_RENDER_CONFIG = Path(r"D:\githubs\deepseek\web_craw\config.toml")
DEFAULT_BASE_URL = "http://127.0.0.1:10020"
DEFAULT_ASK_TIMEOUT_SECONDS = 300
MAX_ASK_TIMEOUT_SECONDS = 24 * 60 * 60
SSE_GRACE_SECONDS = 15.0
MAX_IMAGE_COUNT = 9
MAX_RENDER_PAGES = MAX_IMAGE_COUNT
MAX_PAGE_BYTES = 8 * 1024 * 1024
MAX_TOTAL_BYTES = 48 * 1024 * 1024
MAX_PAGE_HEIGHT = 4096
MAX_RENDER_STDOUT_BYTES = 65 * 1024 * 1024

DEFAULT_CONFIG = f"""\
[noticer]
# CPUI 进程内 Noticer 的根地址；脚本会按需拼接 /v1/send、/v1/ask 等端点。
url = "{DEFAULT_BASE_URL}"
# 多账号时选择默认 bridge；只有一个 bridge 时可省略。
# default_bridge = "main"
timeout_seconds = 10
# 遇到 503 等明确失败时的重试次数；超时与结果不明不会重发。
retries = 2
# 提问默认等待回复的秒数（1–86400），可用 --ask-timeout 单次覆盖。
ask_timeout_seconds = {DEFAULT_ASK_TIMEOUT_SECONDS}

# 令牌即账号：每个 bridge 使用自己的令牌，配置格式与 ica_native.toml 的账号对应。
[noticer.bridges.main]
token = ""
# 该账号的默认房间名；也可每次用 --room、--group 或 --room-id 指定。
room = "bot"

[render]
binary = "{str(DEFAULT_RENDER_BIN).replace(chr(92), '/')}"
config = "{str(DEFAULT_RENDER_CONFIG).replace(chr(92), '/')}"
theme = "dark"
timeout_seconds = 60
"""

STATE_LABELS = {
    "start": ("🛠️ ▶️", "开始"),
    "progress": ("🔄 ▶️", "进行中"),
    "blocked": ("⚠️ ⏸️", "暂停 · 等待继续"),
    "complete": ("✅ ⏹️", "结束 · 已完成"),
}
RETRIABLE_HTTP_STATUSES = {503}


class ConfigError(ValueError):
    """本地配置缺失或无效。"""


class ImageError(ValueError):
    """本地交付图片不可读、格式不支持或超限。"""


class RenderError(RuntimeError):
    """Markdown 渲染不可用或结果无效。"""


class SendError(RuntimeError):
    """noticer 发送失败。"""

    def __init__(self, message: str, status: int | None = None) -> None:
        super().__init__(message)
        self.status = status


class ChineseArgumentParser(argparse.ArgumentParser):
    """使用中文标题和错误前缀的参数解析器。"""

    def format_usage(self) -> str:
        return super().format_usage().replace("usage:", "用法：", 1)

    def format_help(self) -> str:
        return super().format_help().replace("usage:", "用法：", 1)

    def error(self, message: str) -> None:
        self.print_usage(sys.stderr)
        self.exit(2, f"{self.prog}: 错误：{message}\n")


@dataclass(frozen=True)
class RenderedImage:
    base64_data: str
    mime: str
    width: int
    height: int
    byte_count: int


@dataclass(frozen=True)
class LocalImage:
    base64_data: str
    mime: str
    byte_count: int


def load_images(paths: list[str]) -> list[LocalImage]:
    """按指定顺序读取原始图片；全部校验通过后调用方才能发送。"""
    if not 1 <= len(paths) <= MAX_IMAGE_COUNT:
        raise ImageError(f"交付图片数量必须在 1 到 {MAX_IMAGE_COUNT} 之间")
    images = []
    total_bytes = 0
    for index, value in enumerate(paths, 1):
        path = Path(value).expanduser()
        try:
            if not path.is_file():
                raise ImageError(f"第 {index} 张图片不存在或不是普通文件")
            with path.open("rb") as image_file:
                data = image_file.read(MAX_PAGE_BYTES + 1)
        except (OSError, ValueError) as exc:
            if isinstance(exc, ImageError):
                raise
            raise ImageError(f"第 {index} 张图片无法读取：{type(exc).__name__}") from exc
        if not data:
            raise ImageError(f"第 {index} 张图片为空")
        if len(data) > MAX_PAGE_BYTES:
            raise ImageError(f"第 {index} 张图片超过 {MAX_PAGE_BYTES} 字节限制")
        total_bytes += len(data)
        if total_bytes > MAX_TOTAL_BYTES:
            raise ImageError(f"交付图片总量超过 {MAX_TOTAL_BYTES} 字节限制")
        # 与 noticer 的文件签名检查保持一致，不依赖扩展名、不转码。
        if data.startswith(b"\x89PNG\r\n\x1a\n"):
            mime = "image/png"
        elif data.startswith(b"\xff\xd8\xff"):
            mime = "image/jpeg"
        elif data.startswith((b"GIF87a", b"GIF89a")):
            mime = "image/gif"
        elif len(data) >= 12 and data.startswith(b"RIFF") and data[8:12] == b"WEBP":
            mime = "image/webp"
        else:
            raise ImageError(f"第 {index} 张图片格式不支持；仅接受 PNG、JPEG、GIF、WebP")
        images.append(LocalImage(base64.b64encode(data).decode("ascii"), mime, len(data)))
    return images


def config_path() -> Path:
    override = os.environ.get("NOTICER_PROGRESS_CONFIG", "").strip()
    if override:
        return Path(override).expanduser()

    if os.name == "nt":
        fallback = Path.home() / "AppData" / "Local"
        root = Path(os.environ.get("LOCALAPPDATA", str(fallback)))
    else:
        root = Path(
            os.environ.get("XDG_CONFIG_HOME", str(Path.home() / ".config"))
        ).expanduser()
    return root / "noticer-progress" / "config.toml"


def initialize_config(path: Path) -> bool:
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        with path.open("x", encoding="utf-8", newline="\n") as config_file:
            config_file.write(DEFAULT_CONFIG)
    except FileExistsError:
        return False
    return True


def load_config(path: Path) -> dict[str, Any]:
    if not path.is_file():
        raise ConfigError(f"配置文件不存在：{path}；请先运行 --init-config")
    try:
        with path.open("rb") as config_file:
            parsed = tomllib.load(config_file)
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise ConfigError(f"无法读取配置文件 {path}：{exc}") from exc

    section = parsed.get("noticer")
    if not isinstance(section, dict):
        raise ConfigError(f"配置文件 {path} 缺少 [noticer] 表")
    render = parsed.get("render", {})
    if not isinstance(render, dict):
        raise ConfigError(f"配置文件 {path} 的 [render] 必须是表")
    return parsed


def string_value(
    config: dict[str, Any],
    key: str,
    default: str = "",
    *,
    section: str = "noticer",
) -> str:
    value = config.get(key, default)
    if not isinstance(value, str):
        raise ConfigError(f"{section}.{key} 必须是字符串")
    return value.strip()


def integer_value(
    config: dict[str, Any],
    key: str,
    default: int,
    *,
    section: str = "noticer",
) -> int:
    value = config.get(key, default)
    if isinstance(value, bool) or not isinstance(value, int):
        raise ConfigError(f"{section}.{key} 必须是整数")
    return value


_CLI_TEXT_ESCAPE_RE = re.compile(
    r"`[^`\n]+`"
    r"|\\\\([rn])"
    r"|(?<![A-Za-z0-9_])[A-Za-z]:\\n"
    r"|\\(?:r\\)?n"
)


def normalize_cli_text(value: str) -> str:
    """将命令行单行参数中的字面量 \\n 还原为真实换行，同时保护行内代码与盘符路径。"""
    normalized = value.replace("\r\n", "\n").replace("\r", "\n")
    if "\n" in normalized or "\\n" not in normalized:
        return normalized

    def replace(match: re.Match[str]) -> str:
        token = match.group(0)
        if token.startswith("`"):
            return token
        if match.group(1) is not None:
            return f"\\{match.group(1)}"
        if token in {"\\n", "\\r\\n"}:
            return "\n"
        return token

    return _CLI_TEXT_ESCAPE_RE.sub(replace, normalized)


def build_caption(args: argparse.Namespace) -> str:
    emoji, label = STATE_LABELS[args.state]
    task = args.task.strip() if args.task else Path.cwd().name
    return "\n".join(
        [
            f"{emoji} Agent 进度 · {label}",
            f"任务：{task}",
            f"项目：{Path.cwd().name}",
        ]
    )


def build_message(args: argparse.Namespace) -> str:
    lines = [build_caption(args), normalize_cli_text(args.message).strip()]
    if args.detail:
        detail = normalize_cli_text(args.detail).strip()
        if detail:
            lines.append(detail)
    return "\n".join(lines)


def noticer_section(config: dict[str, Any]) -> dict[str, Any]:
    section = config.get("noticer")
    if not isinstance(section, dict):
        raise ConfigError("配置缺少 [noticer] 表")
    return section


def selected_bridge(
    config: dict[str, Any], name: str | None = None
) -> tuple[str, dict[str, Any], str]:
    """选择账号 bridge；令牌只从本地配置读取，绝不出现在错误或日志中。"""
    section = noticer_section(config)
    bridges = section.get("bridges")
    if not isinstance(bridges, dict) or not bridges:
        raise ConfigError("noticer.bridges 至少需要一个带令牌的账号配置")
    if any(not isinstance(value, dict) for value in bridges.values()):
        raise ConfigError("noticer.bridges 下每个账号都必须是表")
    chosen = (name or string_value(section, "default_bridge", "")).strip()
    if not chosen:
        if len(bridges) == 1:
            chosen = next(iter(bridges))
        else:
            raise ConfigError("配置了多个 bridge，请用 --bridge 或 noticer.default_bridge 选择账号")
    if chosen not in bridges:
        raise ConfigError("未知 bridge；请检查 --bridge 或 noticer.default_bridge")
    bridge = bridges[chosen]
    token = string_value(bridge, "token", "", section=f"noticer.bridges.{chosen}")
    if not token:
        raise ConfigError(f"noticer.bridges.{chosen}.token 不能为空")
    if any(ord(character) < 32 or ord(character) == 127 for character in token) or len(token) > 1024:
        raise ConfigError(f"noticer.bridges.{chosen}.token 格式无效")
    return chosen, bridge, token


def base_url(config: dict[str, Any]) -> str:
    section = noticer_section(config)
    raw = string_value(section, "url", DEFAULT_BASE_URL)
    try:
        url = urlsplit(raw)
    except ValueError as exc:
        raise ConfigError("noticer.url 格式无效") from exc
    if url.scheme not in {"http", "https"} or not url.netloc or url.query or url.fragment:
        raise ConfigError("noticer.url 必须是带主机的 http/https 根地址，且不含查询参数")
    path = url.path.rstrip("/")
    for suffix in ("/v1/send/direct", "/v1/send", "/v1/ask/direct", "/v1/ask"):
        if path.endswith(suffix):
            path = path[: -len(suffix)]
            break
    return urlunsplit((url.scheme, url.netloc, path.rstrip("/"), "", ""))


def endpoint(config: dict[str, Any], path: str) -> str:
    url = urlsplit(base_url(config))
    return urlunsplit((url.scheme, url.netloc, url.path.rstrip("/") + path, "", ""))


def request_timing(config: dict[str, Any]) -> tuple[float, int]:
    section = noticer_section(config)
    timeout = integer_value(section, "timeout_seconds", 10, section="noticer")
    retries = integer_value(section, "retries", 2, section="noticer")
    if timeout < 1 or timeout > 120:
        raise ConfigError("noticer.timeout_seconds 必须在 1 到 120 之间")
    if retries < 0 or retries > 5:
        raise ConfigError("noticer.retries 必须在 0 到 5 之间")
    return float(timeout), retries


def resolve_request(
    config: dict[str, Any], args: argparse.Namespace
) -> tuple[str, str, dict[str, Any], float, int, str]:
    """解析账号、路由与请求体；返回 (url, token, payload, timeout, retries, bridge)。"""
    section = noticer_section(config)
    bridge_name, bridge, token = selected_bridge(config, args.bridge)
    timeout, retries = request_timing(config)
    if not getattr(args, "ask", False) and (
        getattr(args, "responders", None) or getattr(args, "ask_timeout", None) is not None
    ):
        raise ConfigError("--responder 与 --ask-timeout 只能与 --ask 一起使用")
    message = build_message(args)

    direct = False
    room_id = 0
    if args.room is not None or args.group is not None:
        direct = False
    elif args.room_id is not None:
        direct = True
        room_id = args.room_id
        if room_id == 0:
            raise ConfigError("room_id 必须为非零整数")
    else:
        configured = string_value(bridge, "room", "", section=f"noticer.bridges.{bridge_name}")
        if configured:
            direct = False
        else:
            raise ConfigError("未指定目标房间：请用 --room、--group、--room-id，或配置 noticer.bridges.<bridge>.room")

    ask = bool(getattr(args, "ask", False))
    if direct:
        path = "/v1/ask/direct" if ask else "/v1/send/direct"
        payload: dict[str, Any] = {"room_id": room_id, "message": message}
    else:
        path = "/v1/ask" if ask else "/v1/send"
        if args.group is not None:
            room = resolve_group(config, args.group, bridge=bridge_name)
        elif args.room is not None:
            room = args.room.strip()
        else:
            room = string_value(bridge, "room", "", section=f"noticer.bridges.{bridge_name}")
        if not room:
            raise ConfigError("房间名不能为空；请设置 --room 或 noticer.bridges.<bridge>.room")
        payload = {"room": room, "message": message}

    if ask:
        ask_timeout = args.ask_timeout
        if ask_timeout is None:
            ask_timeout = integer_value(
                section,
                "ask_timeout_seconds",
                DEFAULT_ASK_TIMEOUT_SECONDS,
                section="noticer",
            )
        if ask_timeout < 1 or ask_timeout > MAX_ASK_TIMEOUT_SECONDS:
            raise ConfigError(f"提问超时必须在 1 到 {MAX_ASK_TIMEOUT_SECONDS} 秒之间")
        responders = getattr(args, "responders", None) or []
        if responders:
            if any(qq <= 0 for qq in responders):
                raise ConfigError("--responder 必须是正整数 QQ 号")
            payload["responders"] = list(dict.fromkeys(responders))
        payload["timeout_seconds"] = ask_timeout

    return endpoint(config, path), token, payload, timeout, retries, bridge_name


def list_rooms(
    config: dict[str, Any], *, bridge: str | None = None, group: int | None = None
) -> list[str]:
    """按所选 bridge 的令牌查询账号房间表，可按群号过滤；只返回名称。"""
    _, _, token = selected_bridge(config, bridge)
    timeout, _ = request_timing(config)
    status_url = endpoint(config, "/status")
    headers = {"Authorization": f"Bearer {token}", "User-Agent": "noticer-progress-skill/2.0"}
    try:
        with urlopen(Request(status_url, headers=headers, method="GET"), timeout=timeout) as response:
            status = json.load(response)
    except HTTPError as exc:
        # 不回显 /status 响应体，以免其中含有真实会话数据。
        exc.close()
        raise SendError(f"房间查询失败：HTTP {exc.code}", exc.code) from exc
    except (URLError, OSError, ValueError) as exc:
        raise SendError(f"房间查询失败：{type(exc).__name__}") from exc
    rooms = status.get("rooms") if isinstance(status, dict) else None
    if not isinstance(rooms, dict):
        raise SendError("房间查询失败：响应缺少 rooms 对象")
    return sorted(
        name for name, room in rooms.items()
        if isinstance(room, dict) and room.get("configured") is True
        and isinstance(room.get("room_id"), int)
        and not isinstance(room["room_id"], bool) and room["room_id"] != 0
        and (group is None or room["room_id"] == -abs(group))
        and name and name == name.strip() and name.isprintable()
    )


def resolve_group(config: dict[str, Any], group: int, *, bridge: str | None = None) -> str:
    """正群号和负群 room_id 只匹配群；同群多别名按名称稳定选取。"""
    if group == 0:
        raise ConfigError("群号不能为 0")
    names = list_rooms(config, bridge=bridge, group=group)
    if not names:
        raise SendError("该群没有已配置的白名单房间，未发送；请核对群号或白名单")
    return names[0]

def resolve_render_settings(
    config: dict[str, Any], args: argparse.Namespace
) -> tuple[Path, Path, str, float]:
    binary_value = (
        args.render_bin
        or string_value(
            config,
            "binary",
            str(DEFAULT_RENDER_BIN),
            section="render",
        )
    )
    config_value = (
        args.render_config
        or string_value(
            config,
            "config",
            str(DEFAULT_RENDER_CONFIG),
            section="render",
        )
    )
    theme = args.render_theme or string_value(
        config,
        "theme",
        "dark",
        section="render",
    )
    if theme not in {"dark", "light"}:
        raise ConfigError("render.theme 必须是 dark 或 light")
    timeout = integer_value(
        config,
        "timeout_seconds",
        60,
        section="render",
    )
    if timeout < 1 or timeout > 300:
        raise ConfigError("render.timeout_seconds 必须在 1 到 300 之间")

    binary = Path(binary_value).expanduser()
    if not binary.is_file():
        found = shutil.which(binary_value)
        if found is None:
            raise RenderError(f"renderer 不存在：{binary}")
        binary = Path(found)
    render_config = Path(config_value).expanduser()
    return binary, render_config, theme, float(timeout)


def render_markdown(
    markdown: str,
    config: dict[str, Any],
    args: argparse.Namespace,
) -> list[RenderedImage]:
    binary, render_config, theme, timeout = resolve_render_settings(config, args)
    command = [
        str(binary),
        "--config",
        str(render_config),
        "--theme",
        theme,
        "--base64",
    ]
    creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    with tempfile.TemporaryFile() as stdout_file:
        try:
            process = subprocess.Popen(
                command,
                stdin=subprocess.PIPE,
                stdout=stdout_file,
                stderr=subprocess.PIPE,
                creationflags=creationflags,
            )
            _, stderr = process.communicate(
                input=markdown.encode("utf-8"),
                timeout=timeout,
            )
        except subprocess.TimeoutExpired as exc:
            process.kill()
            process.communicate()
            raise RenderError(f"renderer 超时（{timeout:g}s）") from exc
        except OSError as exc:
            raise RenderError(f"无法启动 renderer：{exc}") from exc

        if process.returncode != 0:
            detail = stderr.decode("utf-8", errors="replace").strip()
            if len(detail) > 500:
                detail = detail[:500] + "…"
            raise RenderError(
                f"renderer 退出码 {process.returncode}"
                + (f"：{detail}" if detail else "")
            )
        output_size = stdout_file.tell()
        if output_size > MAX_RENDER_STDOUT_BYTES:
            raise RenderError(
                f"renderer JSON 过大（{output_size} bytes，最大 {MAX_RENDER_STDOUT_BYTES}）"
            )
        stdout_file.seek(0)
        output = stdout_file.read()

    try:
        parsed = json.loads(output.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise RenderError(f"renderer 输出不是有效 JSON：{exc}") from exc
    return validate_render_output(parsed)


def validate_render_output(value: object) -> list[RenderedImage]:
    if not isinstance(value, dict) or set(value) != {"pages"}:
        raise RenderError("renderer JSON 必须只包含 pages")
    pages = value.get("pages")
    if not isinstance(pages, list) or not 1 <= len(pages) <= MAX_RENDER_PAGES:
        raise RenderError(f"renderer 页数必须在 1 到 {MAX_RENDER_PAGES} 之间")

    result: list[RenderedImage] = []
    total_bytes = 0
    for index, page in enumerate(pages):
        if not isinstance(page, dict) or set(page) != {
            "base64",
            "mime",
            "width",
            "height",
        }:
            raise RenderError(f"renderer pages[{index}] 字段无效")
        encoded = page.get("base64")
        mime = page.get("mime")
        width = page.get("width")
        height = page.get("height")
        if not isinstance(encoded, str) or not encoded:
            raise RenderError(f"renderer pages[{index}].base64 无效")
        if len(encoded) > ((MAX_PAGE_BYTES + 2) // 3) * 4:
            raise RenderError(f"renderer pages[{index}] Base64 超过单页限制")
        if mime != "image/png":
            raise RenderError(f"renderer pages[{index}].mime 必须是 image/png")
        if (
            isinstance(width, bool)
            or not isinstance(width, int)
            or width <= 0
            or isinstance(height, bool)
            or not isinstance(height, int)
            or not 1 <= height <= MAX_PAGE_HEIGHT
        ):
            raise RenderError(f"renderer pages[{index}] 尺寸无效")
        try:
            decoded = base64.b64decode(encoded, validate=True)
        except (binascii.Error, ValueError) as exc:
            raise RenderError(f"renderer pages[{index}] Base64 无效") from exc
        if len(decoded) > MAX_PAGE_BYTES:
            raise RenderError(f"renderer pages[{index}] PNG 超过 {MAX_PAGE_BYTES} bytes")
        if len(decoded) < 24 or decoded[:8] != b"\x89PNG\r\n\x1a\n":
            raise RenderError(f"renderer pages[{index}] 不是 PNG")
        png_width, png_height = struct.unpack(">II", decoded[16:24])
        if (png_width, png_height) != (width, height):
            raise RenderError(f"renderer pages[{index}] JSON 尺寸与 PNG 不一致")
        total_bytes += len(decoded)
        if total_bytes > MAX_TOTAL_BYTES:
            raise RenderError(f"renderer PNG 总计超过 {MAX_TOTAL_BYTES} bytes")
        result.append(
            RenderedImage(encoded, mime, width, height, len(decoded))
        )
    return result


def attach_images(
    payload: dict[str, Any], images: list[RenderedImage | LocalImage], caption: str
) -> None:
    payload["message"] = caption
    encoded = [
        {"base64": image.base64_data, "type": image.mime}
        for image in images
    ]
    if len(encoded) == 1:
        payload["image"] = encoded[0]
    else:
        payload["images"] = encoded


def response_detail(body: bytes) -> str:
    """仅展示规范错误体中的字符串错误码/说明/请求号；其他响应不回显原文。"""
    try:
        parsed = json.loads(body.decode("utf-8", errors="replace"))
    except (UnicodeError, json.JSONDecodeError):
        return "响应不是结构化错误"
    if not isinstance(parsed, dict) or not isinstance(parsed.get("error"), dict):
        return "响应不是结构化错误"
    error = parsed["error"]
    raw_code = error.get("code")
    raw_message = error.get("message")
    raw_request = parsed.get("request_id")
    code = raw_code.strip() if isinstance(raw_code, str) else ""
    message = " ".join(raw_message.split()) if isinstance(raw_message, str) else ""
    request_id = raw_request.strip() if isinstance(raw_request, str) else ""
    parts = [part for part in (code, message) if part]
    if not parts:
        return "响应不是结构化错误"
    detail = ": ".join(parts[:2])
    if request_id:
        detail += f"（request_id={request_id}）"
    return detail[:300]

def send(
    url: str,
    token: str,
    payload: dict[str, Any],
    timeout: float,
    retries: int,
) -> dict[str, Any]:
    """提交严格 Noticer 请求；只对明确未入队的 503 用同键重试，超时不重发。"""
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    idempotency_key = f"agent-progress-{uuid.uuid4().hex}"
    headers = {
        "Content-Type": "application/json; charset=utf-8",
        "Idempotency-Key": idempotency_key,
        "User-Agent": "noticer-progress-skill/2.0",
        "Authorization": f"Bearer {token}",
    }

    last_error = "未知错误"
    last_status: int | None = None
    for attempt in range(retries + 1):
        request = Request(url, data=body, headers=headers, method="POST")
        try:
            with urlopen(request, timeout=timeout) as response:
                response_body = response.read()
                if not response_body:
                    raise ValueError("noticer 响应为空")
                parsed = json.loads(response_body.decode("utf-8"))
                if not isinstance(parsed, dict):
                    raise ValueError("noticer 响应不是 JSON 对象")
                return parsed
        except HTTPError as exc:
            last_status = exc.code
            try:
                detail = response_detail(exc.read())
            finally:
                exc.close()
            last_error = f"HTTP {exc.code}：{detail}"
            # 504 outcome_unknown、5xx 与 4xx 均不自动重试；只对明确拒绝入队的 503 重试。
            if exc.code not in RETRIABLE_HTTP_STATUSES or attempt >= retries:
                break
            retry_after: float | None = None
            try:
                raw_retry = exc.headers.get("Retry-After") if exc.headers else None
                if raw_retry is not None:
                    retry_after = max(0.0, min(5.0, float(raw_retry)))
            except (TypeError, ValueError):
                retry_after = None
            time.sleep(retry_after if retry_after is not None else min(2**attempt, 4))
            continue
        except (URLError, TimeoutError, socket.timeout, OSError, ValueError) as exc:
            # 请求可能已经送达或仍在服务端处理：结果不明时绝不自动重发。
            raise SendError(f"请求结果不明（不自动重发）：{type(exc).__name__}") from exc

    raise SendError(last_error, last_status)


def cancel_ask(
    config: dict[str, Any], token: str, ask_id: str, timeout: float = 10.0
) -> dict[str, Any] | None:
    """尽力取消未决提问；仅供交互中断使用，返回 None 表示取消请求未确认。"""
    url = endpoint(config, f"/v1/asks/{quote(ask_id, safe='')}/cancel")
    headers = {
        "Content-Type": "application/json; charset=utf-8",
        "Authorization": f"Bearer {token}",
        "User-Agent": "noticer-progress-skill/2.0",
    }
    request = Request(url, data=b"{}", headers=headers, method="POST")
    try:
        with urlopen(request, timeout=timeout) as response:
            parsed = json.loads(response.read().decode("utf-8"))
            return parsed if isinstance(parsed, dict) else None
    except (HTTPError, URLError, TimeoutError, socket.timeout, OSError, ValueError):
        return None


def wait_for_ask(
    config: dict[str, Any],
    token: str,
    ask_id: str,
    ask_timeout: int,
    retries: int,
    on_update=None,
) -> dict[str, Any]:
    """读取单次提问的 SSE 完整快照流直到终态；硬截止定时器可中断慢速逐字节阻塞。"""
    events_url = endpoint(config, f"/v1/asks/{quote(ask_id, safe='')}/events")
    parsed = urlsplit(events_url)
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "text/event-stream",
        "User-Agent": "noticer-progress-skill/2.0",
    }
    # 整个等待过程（含连接、响应头与每行读取）共用同一个硬截止点；
    # 服务端在 ask_timeout 时推送终态，SSE_GRACE_SECONDS 仅留给传输缓冲。
    deadline = time.monotonic() + float(ask_timeout) + SSE_GRACE_SECONDS
    attempts = max(1, retries + 1)
    last_error = "SSE 流在终态前结束"
    terminal_states = {"answered", "expired", "cancelled"}
    for attempt in range(attempts):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            last_error = "等待回复总超时"
            break
        conn = None
        timer: threading.Timer | None = None
        expired = threading.Event()
        try:
            connection_type = HTTPSConnection if parsed.scheme == "https" else HTTPConnection
            conn = connection_type(parsed.hostname, parsed.port, timeout=max(0.05, remaining))
            conn.connect()
            raw_socket = conn.sock
            if raw_socket is None:
                raise OSError("SSE 连接没有可用套接字")
            def interrupt(target=raw_socket) -> None:
                # 定时器直接 shutdown/close 底层套接字，打断 readline 内部不断 reset 的空闲超时。
                expired.set()
                try:
                    target.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                try:
                    target.close()
                except OSError:
                    pass
            timer = threading.Timer(max(0.0, deadline - time.monotonic()), interrupt)
            timer.daemon = True
            timer.start()
            path = parsed.path or "/"
            if parsed.query:
                path += "?" + parsed.query
            conn.request("GET", path, headers=headers)
            response = conn.getresponse()
            if response.status != 200:
                status = response.status
                response.close()
                if status in {401, 403, 404}:
                    raise SendError(f"等待回复失败：HTTP {status}", status)
                last_error = f"HTTP {status}"
            else:
                data_lines: list[str] = []
                while True:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        last_error = "等待回复总超时"
                        break
                    raw_socket.settimeout(max(0.01, remaining))
                    raw = response.readline()
                    if time.monotonic() >= deadline:
                        last_error = "等待回复总超时"
                        break
                    if not raw:
                        last_error = "SSE 流在终态前结束"
                        break
                    line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
                    if line == "":
                        if not data_lines:
                            continue
                        data = "\n".join(data_lines)
                        data_lines = []
                        try:
                            snapshot = json.loads(data)
                        except json.JSONDecodeError as exc:
                            raise SendError("等待回复失败：SSE 数据不是有效 JSON") from exc
                        if not isinstance(snapshot, dict) or not isinstance(snapshot.get("state"), str):
                            raise SendError("等待回复失败：SSE 快照格式无效")
                        if on_update is not None:
                            on_update(snapshot)
                        if snapshot["state"] in terminal_states:
                            return snapshot
                        continue
                    if line.startswith(":"):
                        continue
                    if line.startswith("data:"):
                        value = line[5:]
                        if value.startswith(" "):
                            value = value[1:]
                        data_lines.append(value)
        except SendError:
            raise
        except (HTTPException, TimeoutError, socket.timeout, OSError, UnicodeError) as exc:
            last_error = (
                "等待回复总超时"
                if expired.is_set() or time.monotonic() >= deadline
                else type(exc).__name__
            )
        finally:
            if timer is not None:
                timer.cancel()
            if conn is not None:
                try:
                    conn.close()
                except Exception:
                    pass
        if expired.is_set() or time.monotonic() >= deadline:
            last_error = "等待回复总超时"
            break
        if attempt + 1 < attempts:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                last_error = "等待回复总超时"
                break
            time.sleep(min(2**attempt, 4, remaining))
    raise SendError(f"等待回复失败或连接中断：{last_error}")

def dry_run_output(
    url: str,
    payload: dict[str, Any],
    token: str,
    rendered: list[RenderedImage] | None = None,
    local_images: list[LocalImage] | None = None,
) -> dict[str, Any]:
    output: dict[str, Any] = {
        "url": url,
        "payload": payload.copy(),
        "token_configured": bool(token),
    }
    if rendered or local_images:
        output["payload"].pop("image", None)
        output["payload"].pop("images", None)
    if rendered:
        output["render"] = {
            "page_count": len(rendered),
            "pages": [
                {
                    "mime": image.mime,
                    "width": image.width,
                    "height": image.height,
                    "bytes": image.byte_count,
                }
                for image in rendered
            ],
            "total_bytes": sum(image.byte_count for image in rendered),
        }
    if local_images:
        output["attachments"] = {
            "count": len(local_images),
            "items": [{"mime": image.mime, "bytes": image.byte_count} for image in local_images],
            "total_bytes": sum(image.byte_count for image in local_images),
        }
    return output


def parser() -> argparse.ArgumentParser:
    result = ChineseArgumentParser(
        description="通过 CPUI 进程内 Noticer 上报 Agent 进度、图片或提问等待回复",
        add_help=False,
    )
    result._optionals.title = "选项"
    result.add_argument("-h", "--help", action="help", help="显示帮助并退出")
    result.add_argument("--bridge", metavar="名称", help="选择 noticer.bridges 下的账号配置；默认用 default_bridge 或唯一账号")
    result.add_argument("--state", choices=STATE_LABELS, help="进度状态；blocked 标题带暂停，complete 标题带结束")
    result.add_argument("--task", metavar="任务", help="任务的简短名称")
    result.add_argument("--message", metavar="消息", help="本次进展，保持简洁")
    result.add_argument("--detail", metavar="补充", help="可选的一行补充信息")
    route = result.add_mutually_exclusive_group()
    route.add_argument("--room", metavar="房间", help="仅本次使用该账号允许的房间名，优先于配置中的默认房间")
    route.add_argument("--group", type=int, metavar="群号", help="按 QQ 群号查白名单并发送，未匹配不发送；--dry-run 只查询并预览")
    route.add_argument("--resolve-room-id", type=int, metavar="群号", help="只查 QQ 群号或负群 room_id，输出一个匹配的白名单别名，不发送")
    route.add_argument("--list-rooms", action="store_true", help="查询所选账号允许的房间名，不发送消息或输出房间 ID")
    route.add_argument(
        "--room-id",
        type=int,
        metavar="房间_ID",
        help="使用该账号目录内非零 room_id 直发（POST /v1/send/direct 或 /v1/ask/direct）",
    )
    result.add_argument("--ask", action="store_true", help="以提问方式上报并等待 QQ 回复（POST /v1/ask 与 SSE）")
    result.add_argument(
        "--ask-timeout",
        type=int,
        metavar="秒",
        help=f"本次提问等待回复的秒数（1–{MAX_ASK_TIMEOUT_SECONDS}，默认取配置 ask_timeout_seconds）",
    )
    result.add_argument(
        "--responder",
        dest="responders",
        action="append",
        type=int,
        metavar="QQ",
        help="只接受指定 QQ 号的回复；可重复，仅与 --ask 一起使用",
    )
    result.add_argument(
        "--image",
        action="append",
        metavar="路径",
        help="交付本地图片；可重复。可与 --render 同时使用，合计最多 9 张",
    )
    result.add_argument(
        "--render",
        action="store_true",
        help="将完整进度 Markdown 渲染为一张或多张 PNG；可与 --image 同时使用",
    )
    result.add_argument(
        "--render-theme",
        choices=("dark", "light"),
        help="仅覆盖本次渲染主题",
    )
    result.add_argument(
        "--render-bin",
        metavar="路径",
        help="仅覆盖本次 renderer 路径",
    )
    result.add_argument(
        "--render-config",
        metavar="路径",
        help="仅覆盖本次 web_craw 配置路径",
    )
    result.add_argument(
        "--init-config",
        action="store_true",
        help="在本地配置目录创建模板，已有文件不覆盖",
    )
    result.add_argument(
        "--show-config-path",
        action="store_true",
        help="输出当前本地配置文件路径",
    )
    result.add_argument(
        "--dry-run",
        action="store_true",
        help="读取配置并打印脱敏后的请求，不发送",
    )
    return result


def main() -> int:
    args = parser().parse_args()
    path = config_path()

    if args.show_config_path:
        print(path)
        return 0
    if args.init_config:
        created = initialize_config(path)
        action = "已创建" if created else "已存在，未覆盖"
        print(f"{action}：{path}")
        return 0
    query_only = args.list_rooms or args.resolve_room_id is not None
    ask_options = bool(args.responders) or args.ask_timeout is not None
    if query_only and args.dry_run:
        parser().error("只读房间查询不能与 --dry-run 一起使用；预览群消息请用 --group 和 --dry-run")
    if query_only and (
        args.state or args.message is not None or args.image or args.render or args.ask or ask_options
    ):
        parser().error("只读房间查询不能携带发送或提问参数；按群号发送请用 --group")
    if not args.ask and ask_options:
        parser().error("--responder 与 --ask-timeout 只能与 --ask 一起使用")
    if args.ask_timeout is not None and not 1 <= args.ask_timeout <= MAX_ASK_TIMEOUT_SECONDS:
        parser().error(f"--ask-timeout 必须在 1 到 {MAX_ASK_TIMEOUT_SECONDS} 秒之间")
    if not query_only and (
        not args.state
        or not args.message
        or not normalize_cli_text(args.message).strip()
    ):
        parser().error("发送进度时必须同时提供 --state 和 --message")

    rendered: list[RenderedImage] | None = None
    local_images: list[LocalImage] | None = None
    try:
        config = load_config(path)
        if args.resolve_room_id is not None:
            print(resolve_group(config, args.resolve_room_id, bridge=args.bridge))
            return 0
        if args.list_rooms:
            bridge_name = selected_bridge(config, args.bridge)[0]
            rooms = list_rooms(config, bridge=bridge_name)
            print(f"可用房间（{bridge_name}）：" + (", ".join(rooms) if rooms else "（暂无已配置房间）"))
            return 0
        render_config = config.get("render", {})
        url, token, payload, timeout, retries, bridge_name = resolve_request(config, args)
        plain_payload = payload.copy()
        full_message = build_message(args)
        if args.image:
            local_images = load_images(args.image)
        if args.render:
            try:
                rendered_pages = render_markdown(full_message, render_config, args)
                if local_images:
                    total_count = len(rendered_pages) + len(local_images)
                    if total_count > MAX_IMAGE_COUNT:
                        raise RenderError(
                            f"渲染页数与交付图片合计 {total_count} 张，超过 {MAX_IMAGE_COUNT} 张限制"
                        )
                    total_bytes = sum(img.byte_count for img in rendered_pages) + sum(
                        img.byte_count for img in local_images
                    )
                    if total_bytes > MAX_TOTAL_BYTES:
                        raise RenderError(
                            f"渲染图片与交付图片总计超过 {MAX_TOTAL_BYTES} bytes 限制"
                        )
                rendered = rendered_pages
            except (ConfigError, RenderError) as exc:
                if local_images:
                    print(
                        f"noticer 渲染失败，保留交付图片并降级纯文本配文：{exc}",
                        file=sys.stderr,
                    )
                else:
                    print(f"noticer 渲染失败，降级纯文本：{exc}", file=sys.stderr)

        if rendered and local_images:
            attach_images(payload, [*rendered, *local_images], build_caption(args))
        elif rendered:
            attach_images(payload, rendered, build_caption(args))
        elif local_images:
            attach_images(payload, local_images, full_message)

        if args.dry_run:
            preview = dry_run_output(url, payload, token, rendered, local_images)
            preview["bridge"] = bridge_name
            preview["mode"] = "ask" if args.ask else "send"
            print(json.dumps(preview, ensure_ascii=False, indent=2))
            return 0

        try:
            response = send(url, token, payload, timeout, retries)
        except SendError as exc:
            if rendered and exc.status in {400, 413}:
                fallback_payload = plain_payload.copy()
                if local_images:
                    print(
                        f"noticer 渲染图片请求被拒绝（HTTP {exc.status}），保留交付图片并降级纯文本配文",
                        file=sys.stderr,
                    )
                    attach_images(fallback_payload, local_images, full_message)
                else:
                    print(
                        f"noticer 图片请求被拒绝（HTTP {exc.status}），降级纯文本",
                        file=sys.stderr,
                    )
                response = send(url, token, fallback_payload, timeout, retries)
            else:
                raise
    except (ConfigError, ImageError, RenderError, SendError) as exc:
        print(f"noticer 上报失败：{exc}", file=sys.stderr)
        return 1

    if args.ask:
        ask_id = response.get("ask_id")
        if not isinstance(ask_id, str) or not ask_id:
            print("noticer 上报失败：提问响应缺少 ask_id", file=sys.stderr)
            return 1
        ask_timeout = int(payload.get("timeout_seconds", DEFAULT_ASK_TIMEOUT_SECONDS))
        print(f"noticer 提问已创建，ask_id={ask_id}，等待回复（最多 {ask_timeout} 秒）…", flush=True)
        try:
            snapshot = wait_for_ask(config, token, ask_id, ask_timeout, retries)
        except SendError as exc:
            print(f"noticer 等待回复失败：{exc}", file=sys.stderr)
            return 1
        except KeyboardInterrupt:
            cancel_ask(config, token, ask_id, timeout)
            print("已中断等待并请求取消提问。", file=sys.stderr)
            return 130
        state = snapshot.get("state")
        if state == "answered":
            answer = snapshot.get("answer")
            if not isinstance(answer, dict) or not isinstance(answer.get("text"), str):
                print("noticer 等待回复失败：答案快照格式无效", file=sys.stderr)
                return 1
            sender = answer.get("sender_name")
            if isinstance(sender, str) and sender.strip():
                print(f"已收到回复（{sender.strip()}）：")
            else:
                print("已收到回复：")
            print(answer["text"])
            return 0
        if state == "expired":
            print("等待回复超时：提问已过期（expired）", file=sys.stderr)
            return 1
        if state == "cancelled":
            print("提问已取消（cancelled）", file=sys.stderr)
            return 1
        print(f"noticer 等待回复失败：未知提问状态 {state!r}", file=sys.stderr)
        return 1

    request_id = response.get("request_id")
    suffix = f"，request_id={request_id}" if request_id else ""
    if rendered and local_images:
        print(
            f"noticer 渲染并交付图片成功，共 {len(rendered)} 页渲染图 + {len(local_images)} 张本地图片{suffix}"
        )
    elif local_images:
        print(f"noticer 图片交付成功，共 {len(local_images)} 张{suffix}")
    else:
        print(f"noticer 上报成功{suffix}")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
