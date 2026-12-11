"""Tests helpers/canopy-mail-jmap against a loopback mock JMAP server."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import threading
import unittest

HELPER = Path(__file__).with_name("canopy-mail-jmap")

FAKE_DIALOG = (
    "#!/bin/sh\n"
    "[ \"$FAKE_TOKEN\" = cancel ] && exit 1\n"
    "printf '%s\\n' \"$FAKE_TOKEN\"\n"
)


class MockJmapState:
    def __init__(self):
        self.token = "jmap-secret-token"
        self.address = "alex@fastmail.example"
        self.emails = [
            {
                "id": "e-new",
                "threadId": "thr-2",
                "from": [{"name": "Ada Lovelace", "email": "ada@example.test"}],
                "subject": "Quarterly review",
                "preview": "  Line one\n\tLine two  ",
                "receivedAt": "2026-11-15T10:30:00Z",
                "seen": False,
            },
            {
                "id": "e-old",
                "threadId": "thr-1",
                "from": [{"name": "", "email": "bot@example.test"}],
                "subject": "",
                "preview": "Older note",
                "receivedAt": "2026-11-14T08:00:00+00:00",
                "seen": False,
            },
        ]
        self.updates = []
        self.fail_update_ids = set()
        self.override_api_url = None
        self.redirect_session_to = None
        self.leaked_auth = []


class MockJmapServer:
    def __init__(self, state):
        self.state = state
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, _fmt, *_args):
                pass

            def send_json(self, code, payload):
                raw = json.dumps(payload).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def authorized(self):
                return self.headers.get("Authorization") == f"Bearer {outer.state.token}"

            def do_GET(self):
                if self.path == "/redirect-sink":
                    if self.headers.get("Authorization"):
                        outer.state.leaked_auth.append(self.headers.get("Authorization"))
                    self.send_json(200, {})
                    return
                if not self.authorized():
                    self.send_json(401, {"error": "unauthorized"})
                    return
                if self.path == "/jmap/session":
                    if outer.state.redirect_session_to:
                        self.send_response(302)
                        self.send_header("Location", outer.state.redirect_session_to)
                        self.end_headers()
                        return
                    self.send_json(
                        200,
                        {
                            "username": outer.state.address,
                            "apiUrl": outer.state.override_api_url
                            or f"http://127.0.0.1:{outer.port}/jmap/api",
                            "primaryAccounts": {"urn:ietf:params:jmap:mail": "acc-1"},
                            "accounts": {"acc-1": {"name": outer.state.address}},
                        },
                    )
                    return
                self.send_json(404, {"error": "not found"})

            def do_POST(self):
                if not self.authorized():
                    self.send_json(401, {"error": "unauthorized"})
                    return
                if self.path != "/jmap/api":
                    self.send_json(404, {"error": "not found"})
                    return
                length = int(self.headers.get("Content-Length", "0"))
                body = json.loads(self.rfile.read(length).decode("utf-8"))
                responses = []
                last_query_ids = []
                for name, args, call_id in body.get("methodCalls", []):
                    if name == "Mailbox/get":
                        responses.append([
                            "Mailbox/get",
                            {
                                "accountId": "acc-1",
                                "list": [
                                    {"id": "mb-sent", "name": "Sent", "role": "sent"},
                                    {"id": "mb-inbox", "name": "Inbox", "role": "inbox"},
                                ],
                            },
                            call_id,
                        ])
                    elif name == "Email/query":
                        unseen = [e for e in outer.state.emails if not e["seen"]]
                        last_query_ids = [e["id"] for e in unseen[: args.get("limit", 20)]]
                        responses.append([
                            "Email/query",
                            {
                                "accountId": "acc-1",
                                "ids": last_query_ids,
                                "total": len(unseen),
                            },
                            call_id,
                        ])
                    elif name == "Email/get":
                        wanted = args.get("ids")
                        if wanted is None and "#ids" in args:
                            wanted = last_query_ids
                        wanted = set(wanted or [])
                        items = [
                            {k: v for k, v in e.items() if k != "seen"}
                            for e in outer.state.emails
                            if e["id"] in wanted
                        ]
                        responses.append([
                            "Email/get",
                            {"accountId": "acc-1", "list": items},
                            call_id,
                        ])
                    elif name == "Email/set":
                        updated = {}
                        not_updated = {}
                        for email_id, patch in (args.get("update") or {}).items():
                            outer.state.updates.append((email_id, patch))
                            if email_id in outer.state.fail_update_ids:
                                not_updated[email_id] = {
                                    "type": "cannotCalculateChanges",
                                    "description": "offline",
                                }
                                continue
                            match = next((e for e in outer.state.emails if e["id"] == email_id), None)
                            if match and patch.get("keywords/$seen") is True:
                                match["seen"] = True
                                updated[email_id] = None
                            else:
                                not_updated[email_id] = {"type": "notFound", "description": "missing"}
                        responses.append([
                            "Email/set",
                            {
                                "accountId": "acc-1",
                                "updated": updated,
                                "notUpdated": not_updated,
                            },
                            call_id,
                        ])
                self.send_json(200, {"methodResponses": responses})

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(
            target=self.server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True
        )
        self.thread.start()

    @property
    def session_url(self):
        return f"http://127.0.0.1:{self.port}/jmap/session"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class JmapHelperTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name)
        self.config_file = self.home / "mail-jmap.json"
        self.state = MockJmapState()
        self.mock = MockJmapServer(self.state)
        self.addCleanup(self.mock.close)

        zenity = self.home / "zenity"
        zenity.write_text(FAKE_DIALOG, encoding="utf-8")
        zenity.chmod(zenity.stat().st_mode | stat.S_IXUSR)

        self.write_config({
            "session_url": self.mock.session_url,
            "provider": "Fastmail",
            "inbox_url": "https://mail.example.test/inbox",
        })

    def write_config(self, payload):
        self.config_file.write_text(json.dumps(payload), encoding="utf-8")

    def run_helper(self, verb, request=None, fake_token="jmap-secret-token", config_path=None):
        env = dict(
            os.environ,
            PATH=f"{self.home}:{os.environ.get('PATH', '')}",
            CANOPY_MAIL_JMAP_CONFIG=str(config_path if config_path is not None else self.config_file),
            FAKE_TOKEN=fake_token,
            XDG_CURRENT_DESKTOP="GNOME",
        )
        result = subprocess.run(
            [sys.executable, str(HELPER), verb],
            input=json.dumps(request if request is not None else {}),
            capture_output=True,
            text=True,
            env=env,
            check=True,
        )
        return json.loads(result.stdout)

    def test_check_returns_unread_messages_and_metadata(self):
        answer = self.run_helper("check", {"state": self.state.token})
        self.assertEqual(answer["provider"], "Fastmail")
        self.assertEqual(answer["capabilities"], {"markRead": True})
        self.assertEqual(len(answer["accounts"]), 1)
        account = answer["accounts"][0]
        self.assertEqual(account["address"], "alex@fastmail.example")
        self.assertEqual(account["unread"], 2)
        self.assertEqual(account["inbox"], "https://mail.example.test/inbox")
        first, second = account["messages"]
        self.assertEqual(first["id"], "e-new")
        self.assertEqual(first["from"], "Ada Lovelace")
        self.assertEqual(first["fromAddress"], "ada@example.test")
        self.assertEqual(first["subject"], "Quarterly review")
        self.assertEqual(first["snippet"], "Line one Line two")
        self.assertEqual(first["issued"], 1794738600000)
        self.assertEqual(first["link"], "https://mail.example.test/inbox")
        self.assertEqual(second["from"], "bot@example.test")
        self.assertEqual(second["subject"], "(no subject)")

    def test_fastmail_host_builds_thread_deep_links(self):
        import importlib.machinery
        import importlib.util

        loader = importlib.machinery.SourceFileLoader("canopy_mail_jmap_mod", str(HELPER))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        mod = importlib.util.module_from_spec(spec)
        loader.exec_module(mod)
        self.assertTrue(mod.is_fastmail_host("https://api.fastmail.com/jmap/session"))
        self.assertTrue(mod.is_fastmail_host("https://fastmail.com/jmap/session"))
        self.assertFalse(mod.is_fastmail_host("https://evilfastmail.com/jmap/session"))

        orig_discover = mod.discover_session
        orig_call = mod.jmap_call
        try:
            mod.discover_session = lambda _cfg, _tok: (
                f"http://127.0.0.1:{self.mock.port}/jmap/api",
                "acc-1",
                self.state.address,
            )
            mod.jmap_call = orig_call
            self.write_config({"session_url": "https://api.fastmail.com/jmap/session"})
            os.environ["CANOPY_MAIL_JMAP_CONFIG"] = str(self.config_file)
            answer = mod.check({"state": self.state.token})
            self.assertEqual(answer["provider"], "Fastmail")
            account = answer["accounts"][0]
            self.assertEqual(account["inbox"], "https://app.fastmail.com/mail/Inbox")
            self.assertEqual(
                account["messages"][0]["link"],
                "https://app.fastmail.com/mail/Inbox/thr-2",
            )
        finally:
            mod.discover_session = orig_discover
            os.environ.pop("CANOPY_MAIL_JMAP_CONFIG", None)

    def test_empty_inbox_returns_zero_unread(self):
        self.state.emails = []
        answer = self.run_helper("check", {"state": self.state.token})
        self.assertEqual(answer["accounts"][0]["unread"], 0)
        self.assertEqual(answer["accounts"][0]["messages"], [])

    def test_mark_read_sets_seen_keyword_and_handles_not_updated(self):
        self.assertEqual(
            self.run_helper("mark_read", {"state": self.state.token, "id": "e-new"}),
            {},
        )
        self.assertEqual(self.state.updates, [("e-new", {"keywords/$seen": True})])
        after = self.run_helper("check", {"state": self.state.token})
        self.assertEqual(after["accounts"][0]["unread"], 1)
        self.assertEqual([m["id"] for m in after["accounts"][0]["messages"]], ["e-old"])

        self.state.fail_update_ids.add("e-old")
        failed = self.run_helper("mark_read", {"state": self.state.token, "id": "e-old"})
        self.assertEqual(failed, {"error": "offline"})

    def test_missing_or_rejected_token_returns_locked(self):
        self.assertEqual(
            self.run_helper("check", {"state": None}),
            {"locked": True, "provider": "Fastmail"},
        )
        self.assertEqual(
            self.run_helper("check", {"state": "wrong-token"}),
            {"locked": True, "provider": "Fastmail"},
        )
        self.assertEqual(
            self.run_helper("mark_read", {"state": "wrong-token", "id": "e-new"}),
            {"locked": True, "provider": "Fastmail"},
        )

    def test_secret_command_supplies_token_without_prompt(self):
        self.write_config({
            "session_url": self.mock.session_url,
            "provider": "Fastmail",
            "secret_command": [sys.executable, "-c", f"print({self.state.token!r})"],
        })
        answer = self.run_helper("check", {"state": None})
        self.assertEqual(answer["accounts"][0]["unread"], 2)

    def test_unlock_prompts_via_zenity_and_writes_no_secret_to_disk(self):
        before = set(self.home.rglob("*"))
        self.assertEqual(
            self.run_helper("unlock", {"state": None}, fake_token="ephemeral-tok-99"),
            {"state": "ephemeral-tok-99"},
        )
        self.assertEqual(
            self.run_helper("unlock", {"state": None}, fake_token="cancel"),
            {"cancelled": True},
        )
        after = set(self.home.rglob("*"))
        self.assertEqual(before, after)
        for path in after:
            if path.is_file():
                self.assertNotIn("ephemeral-tok-99", path.read_text(encoding="utf-8", errors="ignore"))

    def test_missing_config_returns_clear_error(self):
        answer = self.run_helper("check", {"state": None}, config_path=self.home / "missing.json")
        self.assertIn("Missing JMAP config", answer["error"])

    def test_rejects_unencrypted_remote_urls_and_redirects(self):
        self.write_config({
            "session_url": "http://jmap.example.com/jmap/session",
            "provider": "Example",
        })
        answer = self.run_helper("check", {"state": self.state.token})
        self.assertIn("https", answer["error"])

        self.write_config({
            "session_url": self.mock.session_url,
            "provider": "Fastmail",
        })
        self.state.override_api_url = "http://evil.example.com/jmap/api"
        bad_api = self.run_helper("check", {"state": self.state.token})
        self.assertIn("https", bad_api["error"])
        self.state.override_api_url = None

        self.state.redirect_session_to = f"http://127.0.0.1:{self.mock.port}/redirect-sink"
        redirected = self.run_helper("check", {"state": self.state.token})
        self.assertIn("redirect", redirected["error"].lower())
        self.assertEqual(self.state.leaked_auth, [])


if __name__ == "__main__":
    unittest.main()
