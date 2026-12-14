"""新版 noticer-progress 的路由、鉴权、重试、提问 SSE 与图片交付测试；不向真实房间发消息。"""

import base64
import contextlib
import io
import json
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

import report_progress as report


def make_config(url="http://127.0.0.1:10020", *, default_bridge="main", with_alt=True):
    bridges = {"main": {"token": "main-test-token", "room": "bot"}}
    if with_alt:
        bridges["alt"] = {"token": "alt-test-token", "room": "notice"}
    return {
        "noticer": {
            "url": url,
            "default_bridge": default_bridge,
            "timeout_seconds": 2,
            "retries": 1,
            "ask_timeout_seconds": 30,
            "bridges": bridges,
        },
        "render": {},
    }


class ArgsMixin:
    def args(self, *extra):
        return report.parser().parse_args([
            "--state", "progress", "--task", "路由测试", "--message", "测试消息", *extra
        ])


class RoutingTests(ArgsMixin, unittest.TestCase):
    def test_default_bridge_uses_named_send_endpoint(self):
        config = make_config()
        snapshot = json.loads(json.dumps(config))
        url, token, payload, _, _, bridge = report.resolve_request(config, self.args())
        self.assertEqual((bridge, token), ("main", "main-test-token"))
        self.assertEqual(payload["room"], "bot")
        self.assertTrue(url.endswith("/v1/send"))
        self.assertNotIn("room_id", payload)
        self.assertEqual(config, snapshot)

    def test_bridge_option_selects_account_token_and_default_room(self):
        config = make_config()
        url, token, payload, *_ , bridge = report.resolve_request(config, self.args("--bridge", "alt"))
        self.assertEqual((bridge, token), ("alt", "alt-test-token"))
        self.assertEqual(payload["room"], "notice")
        self.assertTrue(url.endswith("/v1/send"))

    def test_single_bridge_auto_selects_and_multiple_need_explicit_choice(self):
        single = make_config(default_bridge="", with_alt=False)
        _, token, *_ = report.resolve_request(single, self.args())
        self.assertEqual(token, "main-test-token")
        ambiguous = make_config(default_bridge="")
        with self.assertRaisesRegex(report.ConfigError, "--bridge"):
            report.resolve_request(ambiguous, self.args())

    def test_missing_or_empty_token_is_rejected_without_echoing_secret(self):
        config = make_config()
        config["noticer"]["bridges"]["main"]["token"] = "   "
        with self.assertRaises(report.ConfigError) as raised:
            report.resolve_request(config, self.args())
        self.assertIn("token", str(raised.exception))
        config = make_config()
        config["noticer"]["bridges"]["main"]["token"] = "line1\nline2"
        with self.assertRaisesRegex(report.ConfigError, "token 格式无效"):
            report.resolve_request(config, self.args())

    def test_explicit_room_overrides_default_and_is_trimmed(self):
        url, token, payload, *_ = report.resolve_request(make_config(), self.args("--room", " other "))
        self.assertEqual(payload["room"], "other")
        self.assertEqual(token, "main-test-token")
        self.assertTrue(url.endswith("/v1/send"))

    def test_direct_room_id_uses_same_account_token(self):
        url, token, payload, *_ = report.resolve_request(make_config(), self.args("--room-id=-456"))
        self.assertEqual((token, payload), ("main-test-token", {"room_id": -456, "message": payload["message"]}))
        self.assertTrue(url.endswith("/v1/send/direct"))
        self.assertNotIn("room", payload)

    def test_zero_room_id_and_empty_room_are_rejected(self):
        with self.assertRaisesRegex(report.ConfigError, "非零"):
            report.resolve_request(make_config(), self.args("--room-id", "0"))
        with self.assertRaisesRegex(report.ConfigError, "房间名不能为空"):
            report.resolve_request(make_config(), self.args("--room", "   "))
        config = make_config()
        config["noticer"]["bridges"]["main"]["room"] = ""
        with self.assertRaisesRegex(report.ConfigError, "未指定目标房间"):
            report.resolve_request(config, self.args())

    def test_ask_payload_adds_responders_and_timeout_on_named_and_direct_routes(self):
        args = self.args("--ask", "--responder", "10002", "--responder", "10001", "--responder", "10002", "--ask-timeout", "12")
        url, token, payload, *_ = report.resolve_request(make_config(), args)
        self.assertTrue(url.endswith("/v1/ask"))
        self.assertEqual(payload["room"], "bot")
        self.assertEqual(payload["responders"], [10002, 10001])
        self.assertEqual(payload["timeout_seconds"], 12)
        self.assertEqual(token, "main-test-token")
        direct = report.resolve_request(make_config(), self.args("--ask", "--room-id=-456"))
        self.assertTrue(direct[0].endswith("/v1/ask/direct"))
        self.assertEqual(direct[2]["room_id"], -456)
        self.assertEqual(direct[2]["timeout_seconds"], 30)

    def test_ask_only_options_require_ask(self):
        for extra in (["--responder", "10001"], ["--ask-timeout", "5"]):
            with self.subTest(extra=extra), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                with patch("sys.argv", ["report_progress.py", "--state", "progress", "--message", "x", *extra]):
                    report.main()
        with self.assertRaisesRegex(report.ConfigError, "--ask"):
            report.resolve_request(make_config(), self.args("--responder", "10001"))

    def test_conflicting_route_options_are_rejected(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as raised:
            self.args("--room", "other", "--room-id=-456")
        self.assertEqual(raised.exception.code, 2)

    def test_title_markers_survive_text_and_image_modes(self):
        for state, emoji, marker in (("start", "🛠️ ▶️", "开始"), ("progress", "🔄 ▶️", "进行中"), ("blocked", "⚠️ ⏸️", "暂停"), ("complete", "✅ ⏹️", "结束")):
            with self.subTest(state=state):
                args = report.parser().parse_args(["--state", state, "--task", "通知测试", "--message", "通知标题测试。"])
                payload = report.resolve_request(make_config(), args)[2]
                title = payload["message"].splitlines()[0]
                self.assertTrue(title.startswith(emoji))
                self.assertIn(marker, title)
                image = report.RenderedImage("test-image", "image/png", 1, 1, 1)
                report.attach_images(payload, [image], report.build_caption(args))
                self.assertEqual(payload["message"].splitlines()[0], title)
                self.assertIn("image", payload)


class QueryServerCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        owner = cls
        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                owner.requests.append((self.path, self.headers.get("Authorization")))
                self.send_response(owner.response_status)
                self.end_headers()
                self.wfile.write(owner.response_body)
            def log_message(self, *args):
                pass
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.base_url = f"http://127.0.0.1:{cls.server.server_port}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join(timeout=5)

    def setUp(self):
        type(self).requests = []
        type(self).response_status = 200
        type(self).response_body = json.dumps({"rooms": {
            "other": {"configured": True, "room_id": -456},
            "bot": {"configured": True, "room_id": -123},
            "disabled": {"configured": False, "room_id": 0},
            "zero": {"configured": True, "room_id": 0},
            "boolean": {"configured": True, "room_id": True},
            "malformed": None,
        }}).encode()
        self.config = make_config(self.base_url)

    def run_cli(self, *args):
        output, errors = io.StringIO(), io.StringIO()
        with patch("sys.argv", ["report_progress.py", *args]), patch.object(report, "load_config", return_value=self.config), patch.object(report, "send", return_value={"request_id": "ok"}) as send, contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            status = report.main()
        return status, output.getvalue(), errors.getvalue(), send

    def test_status_query_filters_usable_rooms_and_uses_bridge_auth(self):
        self.assertEqual(report.list_rooms(self.config), ["bot", "other"])
        self.assertEqual(self.requests, [("/status", "Bearer main-test-token")])
        type(self).requests = []
        self.assertEqual(report.list_rooms(self.config, bridge="alt"), ["bot", "other"])
        self.assertEqual(self.requests, [("/status", "Bearer alt-test-token")])

    def test_query_preserves_proxy_prefix_and_base_path(self):
        config = make_config(self.base_url + "/proxy/v1/send")
        report.list_rooms(config)
        self.assertEqual(self.requests[0][0], "/proxy/status")

    def test_resolve_group_matches_only_groups_and_picks_sorted_alias(self):
        type(self).response_body = json.dumps({"rooms": {
            "second": {"configured": True, "room_id": -456},
            "first": {"configured": True, "room_id": -456},
            "disabled": {"configured": False, "room_id": -456},
            "account": {"configured": True, "room_id": 456},
        }}).encode()
        for group in ("456", "-456"):
            status, output, errors, send = self.run_cli("--resolve-room-id", group)
            self.assertEqual((status, output, errors), (0, "first\n", ""))
            send.assert_not_called()

    def test_group_send_uses_named_endpoint_and_selected_bridge(self):
        status, _, errors, send = self.run_cli("--bridge", "alt", "--group", "456", "--state", "complete", "--message", "测试")
        self.assertEqual((status, errors), (0, ""))
        url, token, payload, *_ = send.call_args.args
        self.assertTrue(url.endswith("/v1/send"))
        self.assertEqual((token, payload["room"]), ("alt-test-token", "other"))
        self.assertNotIn("room_id", payload)
        self.assertEqual(self.requests, [("/status", "Bearer alt-test-token")])

    def test_group_never_falls_back_to_default_or_direct(self):
        type(self).response_body = json.dumps({"rooms": {
            "account": {"configured": True, "room_id": 456},
            "disabled": {"configured": False, "room_id": -456},
        }}).encode()
        status, output, errors, send = self.run_cli("--group", "456", "--state", "complete", "--message", "测试")
        self.assertEqual((status, output), (1, ""))
        self.assertIn("白名单", errors)
        send.assert_not_called()

    def test_status_error_does_not_disclose_body_and_stops_send(self):
        type(self).response_status = 401
        type(self).response_body = b"private-room-data"
        with self.assertRaises(report.SendError) as raised:
            report.list_rooms(self.config)
        self.assertEqual(raised.exception.status, 401)
        self.assertNotIn("private-room-data", str(raised.exception))
        type(self).response_status = 503
        status, _, errors, send = self.run_cli("--group", "456", "--state", "complete", "--message", "测试")
        self.assertEqual(status, 1)
        self.assertIn("503", errors)
        send.assert_not_called()

    def test_invalid_responses_and_urls_are_rejected(self):
        for body in (b"private-room-data", b"[]", b'{"rooms": []}'):
            with self.subTest(body=body):
                type(self).response_body = body
                with self.assertRaises(report.SendError) as raised:
                    report.list_rooms(self.config)
                self.assertNotIn("private-room-data", str(raised.exception))
        for url in ("ftp://127.0.0.1/x", self.base_url + "?x=1", self.base_url + "#frag"):
            with self.assertRaises(report.ConfigError):
                report.list_rooms(make_config(url))

    def test_list_rooms_prints_bridge_and_names_without_ids_or_tokens(self):
        output = io.StringIO()
        with patch("sys.argv", ["report_progress.py", "--list-rooms", "--bridge", "alt"]), patch.object(report, "load_config", return_value=self.config), patch.object(report, "send") as send, contextlib.redirect_stdout(output):
            self.assertEqual(report.main(), 0)
        send.assert_not_called()
        self.assertIn("alt", output.getvalue())
        self.assertIn("bot, other", output.getvalue())
        self.assertNotIn("-123", output.getvalue())
        self.assertNotIn("alt-test-token", output.getvalue())

    def test_query_only_conflicts_and_group_zero_do_not_touch_network(self):
        self.assertEqual(self.run_cli("--resolve-room-id", "0")[0], 1)
        self.assertEqual(self.requests, [])
        for args in (["--list-rooms", "--dry-run"], ["--resolve-room-id", "456", "--ask"], ["--list-rooms", "--room", "bot"]):
            with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as raised:
                self.run_cli(*args)
            self.assertEqual(raised.exception.code, 2)
        self.assertEqual(self.requests, [])


class SendHttpTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        owner = cls
        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                owner.requests.append((self.path, self.headers.get("Authorization"), self.headers.get("Idempotency-Key"), self.rfile.read(length)))
                index = min(len(owner.requests) - 1, len(owner.responses) - 1)
                status, body, headers = owner.responses[index]
                self.send_response(status)
                for key, value in headers.items():
                    self.send_header(key, value)
                self.end_headers()
                self.wfile.write(body)
            def log_message(self, *args):
                pass
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.url = f"http://127.0.0.1:{cls.server.server_port}/v1/send"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join(timeout=5)

    def setUp(self):
        type(self).requests = []
        type(self).responses = [(200, b'{"status":"ok","request_id":"req-1","room":"bot"}', {})]

    def test_success_sends_bearer_and_idempotency_key(self):
        result = report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 1)
        self.assertEqual(result["request_id"], "req-1")
        path, auth, key, body = self.requests[0]
        self.assertEqual((path, auth), ("/v1/send", "Bearer main-test-token"))
        self.assertTrue(key and key.startswith("agent-progress-"))
        self.assertEqual(json.loads(body), {"room": "bot", "message": "hi"})

    def test_explicit_503_retries_with_same_key_and_payload(self):
        type(self).responses = [
            (503, b'{"status":"error","error":{"code":"queue_unavailable","message":"busy"},"request_id":"r1"}', {"Retry-After": "0"}),
            (200, b'{"status":"ok","request_id":"req-2","room":"bot"}', {}),
        ]
        result = report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 1)
        self.assertEqual(result["request_id"], "req-2")
        self.assertEqual(len(self.requests), 2)
        self.assertEqual(self.requests[0][2], self.requests[1][2])
        self.assertEqual(self.requests[0][3], self.requests[1][3])

    def test_504_outcome_unknown_is_never_retried(self):
        type(self).responses = [
            (504, b'{"status":"error","error":{"code":"outcome_unknown","message":"unknown"},"request_id":"r1"}', {}),
            (200, b'{"status":"ok","request_id":"should-not-happen"}', {}),
        ]
        with self.assertRaises(report.SendError) as raised:
            report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 2)
        self.assertEqual(raised.exception.status, 504)
        self.assertEqual(len(self.requests), 1)
        self.assertIn("outcome_unknown", str(raised.exception))

    def test_transport_timeout_is_not_retried(self):
        with patch.object(report, "urlopen", side_effect=TimeoutError) as opened:
            with self.assertRaises(report.SendError) as raised:
                report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 2)
        self.assertEqual(opened.call_count, 1)
        self.assertIn("不自动重发", str(raised.exception))

    def test_nonstandard_error_body_is_not_echoed(self):
        type(self).responses = [
            (500, b"private-marker main-test-token", {}),
        ]
        with self.assertRaises(report.SendError) as raised:
            report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 0)
        self.assertIn("响应不是结构化错误", str(raised.exception))
        self.assertNotIn("private-marker", str(raised.exception))
        self.assertNotIn("main-test-token", str(raised.exception))

    def test_nested_error_fields_are_not_stringified_into_output(self):
        type(self).responses = [
            (400, b'{"status":"error","error":{"code":{"secret":"main-test-token"},"message":{"nested":"private-marker"}},"request_id":"r1"}', {}),
        ]
        with self.assertRaises(report.SendError) as raised:
            report.send(self.url, "main-test-token", {"room": "bot", "message": "hi"}, 5.0, 0)
        self.assertIn("响应不是结构化错误", str(raised.exception))
        self.assertNotIn("private-marker", str(raised.exception))
        self.assertNotIn("main-test-token", str(raised.exception))


class AskSseTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        owner = cls
        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                owner.posts.append((self.path, self.headers.get("Authorization"), json.loads(self.rfile.read(length))))
                self.respond(200, {"status": "ok", "request_id": "req-ask", "ask_id": "ask-1", "room": "bot"})
            def do_GET(self):
                owner.gets.append((self.path, self.headers.get("Authorization")))
                if owner.truncated_once:
                    owner.truncated_once = False
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Transfer-Encoding", "chunked")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    self.wfile.write(b"20\r\n: partial")
                    self.wfile.flush()
                    return
                if owner.heartbeat_mode:
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    try:
                        for _ in range(40):
                            self.wfile.write(b": ping\n\n")
                            self.wfile.flush()
                            time.sleep(0.02)
                    except OSError:
                        pass
                    return
                if owner.slow_fragment_mode:
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    try:
                        for _ in range(120):
                            # 慢速逐字节发送一个始终没有换行的注释行，模拟 readline 内部不断 recv。
                            self.wfile.write(b":")
                            self.wfile.flush()
                            time.sleep(0.03)
                    except OSError:
                        pass
                    return
                body = owner.sse_body.encode("utf-8")
                self.respond(200, body, {"Content-Type": "text/event-stream"})
            def respond(self, status, body, headers=None):
                payload = body if isinstance(body, bytes) else json.dumps(body).encode("utf-8")
                self.send_response(status)
                response_headers = {"Content-Type": "application/json"}
                response_headers.update(headers or {})
                if "Content-Length" not in response_headers:
                    response_headers["Content-Length"] = str(len(payload))
                for key, value in response_headers.items():
                    self.send_header(key, value)
                self.end_headers()
                self.wfile.write(payload)
            def log_message(self, *args):
                pass
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.url = f"http://127.0.0.1:{cls.server.server_port}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join(timeout=5)

    def setUp(self):
        type(self).posts = []
        type(self).gets = []
        type(self).truncated_once = False
        type(self).heartbeat_mode = False
        type(self).slow_fragment_mode = False
        answered = {"ask_id": "ask-1", "state": "answered", "expires_at": "2026-12-15T00:00:00Z", "answer": {"text": "收到，开始排查。", "sender_id": 10001, "sender_name": "Tester", "room_id": -123, "message_id": "m1", "answered_at": "2026-12-15T00:00:01Z"}}
        pending = {"ask_id": "ask-1", "state": "pending", "expires_at": "2026-12-15T00:00:00Z"}
        type(self).sse_body = "event: state\ndata: " + json.dumps(pending) + "\n\nevent: state\ndata: " + json.dumps(answered) + "\n\n"
        self.config = make_config(self.url)

    def run_ask_cli(self, *extra):
        output, errors = io.StringIO(), io.StringIO()
        argv = ["report_progress.py", "--state", "complete", "--task", "提问测试", "--message", "请确认是否继续？", "--ask", *extra]
        with patch("sys.argv", argv), patch.object(report, "load_config", return_value=self.config), contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            status = report.main()
        return status, output.getvalue(), errors.getvalue()

    def test_ask_cli_creates_question_streams_sse_and_prints_answer(self):
        status, output, errors = self.run_ask_cli("--responder", "10001", "--ask-timeout", "20")
        self.assertEqual((status, errors), (0, ""))
        self.assertEqual(len(self.posts), 1)
        path, auth, payload = self.posts[0]
        self.assertEqual((path, auth), ("/v1/ask", "Bearer main-test-token"))
        self.assertEqual(payload["room"], "bot")
        self.assertEqual(payload["responders"], [10001])
        self.assertEqual(payload["timeout_seconds"], 20)
        self.assertEqual(self.gets, [("/v1/asks/ask-1/events", "Bearer main-test-token")])
        self.assertIn("ask_id=ask-1", output)
        self.assertIn("已收到回复（Tester）", output)
        self.assertIn("收到，开始排查。", output)
        self.assertNotIn("main-test-token", output + errors)

    def test_expired_ask_reports_failure(self):
        expired = {"ask_id": "ask-1", "state": "expired", "expires_at": "2026-12-15T00:00:00Z"}
        type(self).sse_body = "event: state\ndata: " + json.dumps(expired) + "\n\n"
        status, output, errors = self.run_ask_cli()
        self.assertEqual(status, 1)
        self.assertIn("expired", errors)
        self.assertNotIn("已收到回复", output)

    def test_missing_ask_id_in_response_is_reported(self):
        with patch("sys.argv", ["report_progress.py", "--state", "complete", "--message", "问题", "--ask"]), patch.object(report, "load_config", return_value=self.config), patch.object(report, "send", return_value={"status": "ok", "request_id": "r"}), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
            status = report.main()
        self.assertEqual(status, 1)
        self.assertIn("ask_id", errors.getvalue())

    def test_truncated_stream_reconnects_and_receives_terminal_snapshot(self):
        type(self).truncated_once = True
        with patch.object(report.time, "sleep"):
            snapshot = report.wait_for_ask(
                self.config, "main-test-token", "ask-1", 10, 1
            )
        self.assertEqual(snapshot["state"], "answered")
        self.assertEqual(snapshot["answer"]["text"], "收到，开始排查。")
        self.assertEqual(len(self.gets), 2)

    def test_heartbeats_do_not_extend_total_wait_deadline(self):
        type(self).heartbeat_mode = True
        with patch.object(report, "SSE_GRACE_SECONDS", 0.1):
            started = time.monotonic()
            with self.assertRaises(report.SendError) as raised:
                report.wait_for_ask(self.config, "main-test-token", "ask-1", 0.2, 0)
            elapsed = time.monotonic() - started
        self.assertIn("等待回复总超时", str(raised.exception))
        self.assertLess(elapsed, 1.5)

    def test_slow_partial_line_cannot_extend_total_wait_deadline(self):
        type(self).slow_fragment_mode = True
        with patch.object(report, "SSE_GRACE_SECONDS", 0.05):
            started = time.monotonic()
            with self.assertRaises(report.SendError) as raised:
                report.wait_for_ask(self.config, "main-test-token", "ask-1", 0.15, 0)
            elapsed = time.monotonic() - started
        self.assertIn("等待回复总超时", str(raised.exception))
        self.assertLess(elapsed, 1.0)


class ImageAndRenderTests(unittest.TestCase):
    PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aN1sAAAAASUVORK5CYII=")

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.first = self.root / "第一张 image.png"
        self.first.write_bytes(self.PNG)
        self.second = self.root / "第二张.jpg"
        self.second.write_bytes(b"GIF89a" + b"test-data")
        self.config = make_config()

    def run_main(self, extra, **send_options):
        stdout, stderr = io.StringIO(), io.StringIO()
        argv = ["report_progress.py", "--state", "complete", "--task", "交付测试", "--message", "这是交付说明", "--detail", "请按顺序查看", *extra]
        with patch("sys.argv", argv), patch.object(report, "load_config", return_value=self.config), patch.object(report, "send", **send_options) as send, patch.object(report, "render_markdown") as render, contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = report.main()
        render.assert_not_called()
        return result, stdout.getvalue(), stderr.getvalue(), send

    def test_type_comes_from_signature_not_filename(self):
        self.assertEqual(report.load_images([str(self.second)])[0].mime, "image/gif")
        for data, mime in ((self.PNG, "image/png"), (b"\xff\xd8\xffsample", "image/jpeg"), (b"GIF87asample", "image/gif"), (b"RIFF\x00\x00\x00\x00WEBPsample", "image/webp")):
            path = self.root / "unknown.extension"
            path.write_bytes(data)
            self.assertEqual(report.load_images([str(path)])[0].mime, mime)

    def test_single_image_preserves_bytes_and_full_delivery_caption(self):
        result, stdout, stderr, send = self.run_main(["--image", str(self.first)], return_value={"request_id": "test"})
        self.assertEqual((result, stderr), (0, ""))
        self.assertIn("交付成功", stdout)
        payload = send.call_args.args[2]
        self.assertEqual(base64.b64decode(payload["image"]["base64"]), self.PNG)
        self.assertNotIn("images", payload)
        self.assertIn("这是交付说明", payload["message"])
        self.assertIn("请按顺序查看", payload["message"])
        self.assertTrue(payload["message"].startswith("✅ ⏹️"))
        self.assertEqual(payload["room"], "bot")
        self.assertNotIn(str(self.root), json.dumps(payload))

    def test_multiple_images_preserve_order_and_bridge_room_override(self):
        result, _, _, send = self.run_main(["--bridge", "alt", "--image", str(self.second), "--image", str(self.first), "--room", "other"], return_value={})
        self.assertEqual(result, 0)
        self.assertEqual(send.call_args.args[1], "alt-test-token")
        payload = send.call_args.args[2]
        self.assertEqual(payload["room"], "other")
        self.assertEqual([image["type"] for image in payload["images"]], ["image/gif", "image/png"])
        self.assertEqual(base64.b64decode(payload["images"][1]["base64"]), self.PNG)

    def test_any_invalid_file_prevents_entire_delivery(self):
        invalid = self.root / "not-image.png"
        invalid.write_text("not an image", encoding="utf-8")
        empty = self.root / "empty.png"
        empty.touch()
        for path in (self.root / "missing.png", self.root, invalid, empty):
            with self.subTest(path=path.name):
                result, stdout, stderr, send = self.run_main(["--image", str(self.first), "--image", str(path)])
                self.assertEqual(result, 1)
                send.assert_not_called()
                self.assertNotIn("成功", stdout)
                self.assertIn("第 2 张", stderr)

    def test_dry_run_hides_secrets_base64_and_paths(self):
        result, stdout, stderr, send = self.run_main(["--image", str(self.first), "--image", str(self.second), "--dry-run"])
        self.assertEqual((result, stderr), (0, ""))
        send.assert_not_called()
        preview = json.loads(stdout)
        self.assertEqual(preview["bridge"], "main")
        self.assertEqual(preview["mode"], "send")
        self.assertEqual(preview["attachments"]["count"], 2)
        self.assertTrue(preview["token_configured"])
        for secret in ("base64", "main-test-token", str(self.root), self.first.name, '"image"', '"images"'):
            self.assertNotIn(secret, stdout)

    def test_explicit_image_failure_never_falls_back_to_text(self):
        for status in (400, 413, 503, None):
            with self.subTest(status=status):
                result, stdout, stderr, send = self.run_main(["--image", str(self.first)], side_effect=report.SendError("test failure", status))
                self.assertEqual(result, 1)
                self.assertEqual(send.call_count, 1)
                self.assertNotIn("成功", stdout)
                self.assertNotIn("降级", stderr)

    def test_render_and_local_image_combine_in_order(self):
        rendered_page = report.RenderedImage(base64.b64encode(self.PNG).decode("ascii"), "image/png", 1, 1, len(self.PNG))
        stdout, stderr = io.StringIO(), io.StringIO()
        argv = ["report_progress.py", "--state", "complete", "--task", "图文联合", "--message", "## 分析\n- 第一点", "--detail", "补充说明", "--render", "--image", str(self.second), "--image", str(self.first)]
        with patch("sys.argv", argv), patch.object(report, "load_config", return_value=self.config), patch.object(report, "render_markdown", return_value=[rendered_page]) as render, patch.object(report, "send", return_value={"request_id": "combo"}) as send, contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = report.main()
        self.assertEqual((result, stderr.getvalue()), (0, ""))
        self.assertIn("1 页渲染图 + 2 张本地图片", stdout.getvalue())
        self.assertIn("## 分析\n- 第一点", render.call_args.args[0])
        payload = send.call_args.args[2]
        self.assertEqual([item["type"] for item in payload["images"]], ["image/png", "image/gif", "image/png"])
        self.assertTrue(payload["message"].startswith("✅ ⏹️"))
        self.assertNotIn("## 分析", payload["message"])

    def test_combined_http_413_falls_back_to_local_images_only(self):
        rendered_page = report.RenderedImage(base64.b64encode(self.PNG).decode("ascii"), "image/png", 1, 1, len(self.PNG))
        stdout, stderr = io.StringIO(), io.StringIO()
        argv = ["report_progress.py", "--state", "complete", "--task", "超限降级", "--message", "正文内容", "--render", "--image", str(self.first)]
        with patch("sys.argv", argv), patch.object(report, "load_config", return_value=self.config), patch.object(report, "render_markdown", return_value=[rendered_page]), patch.object(report, "send", side_effect=[report.SendError("too large", 413), {"request_id": "ok"}]) as send, contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = report.main()
        self.assertEqual(result, 0)
        self.assertEqual(send.call_count, 2)
        self.assertIn("保留交付图片", stderr.getvalue())
        fallback_payload = send.call_args_list[1].args[2]
        self.assertIn("image", fallback_payload)
        self.assertNotIn("images", fallback_payload)
        self.assertIn("正文内容", fallback_payload["message"])

    def test_render_and_local_image_limits_still_apply(self):
        with patch.object(Path, "open") as opened, self.assertRaises(report.ImageError):
            report.load_images([str(self.first)] * 10)
        opened.assert_not_called()
        with patch.object(report, "MAX_PAGE_BYTES", len(self.PNG) - 1):
            with self.assertRaises(report.ImageError):
                report.load_images([str(self.first)])
        with patch.object(report, "MAX_TOTAL_BYTES", len(self.PNG)):
            result, _, _, send = self.run_main(["--image", str(self.first), "--image", str(self.first)])
        self.assertEqual(result, 1)
        send.assert_not_called()


class CliNewlineTests(ArgsMixin, unittest.TestCase):
    def test_literal_newlines_are_unescaped_when_single_line(self):
        args = report.parser().parse_args(["--state", "progress", "--task", "换行测试", "--message", r"## 标题\n\n- 第一项\r\n- 第二项", "--detail", r"补充1\n补充2"])
        payload = report.resolve_request(make_config(), args)[2]
        self.assertNotIn(r"\n", payload["message"])
        self.assertIn("## 标题\n\n- 第一项\n- 第二项\n补充1\n补充2", payload["message"])

    def test_preserves_inline_code_drive_paths_and_real_newlines(self):
        raw = "第一行\n路径 C:\\new\\file 与 \\n 保持原样，`\\n` 也不变"
        args = report.parser().parse_args(["--state", "progress", "--task", "路径", "--message", raw])
        payload = report.resolve_request(make_config(), args)[2]
        self.assertIn(raw, payload["message"])

    def test_init_config_template_parses_with_new_bridge_schema(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "nested" / "config.toml"
            self.assertTrue(report.initialize_config(path))
            self.assertFalse(report.initialize_config(path))
            import tomllib
            parsed = tomllib.loads(path.read_text(encoding="utf-8"))
            self.assertIn("url", parsed["noticer"])
            self.assertIn("main", parsed["noticer"]["bridges"])
            self.assertNotIn("direct_token", parsed["noticer"])


if __name__ == "__main__":
    unittest.main()
