"""Tests helpers/canopy-mail-imap against a loopback mock IMAP server."""

import json
import os
from pathlib import Path
import re
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import tempfile
import threading
import unittest

HELPER = Path(__file__).with_name("canopy-mail-imap")

FAKE_DIALOG = (
    "#!/bin/sh\n"
    "[ \"$FAKE_PASS\" = cancel ] && exit 1\n"
    "printf '%s\\n' \"$FAKE_PASS\"\n"
)


class MockImapState:
    def __init__(self):
        self.username = "sam@imap.example"
        self.password = "imap-secret-pass"
        self.messages = {}
        self.commands = []
        self.implicit_seen_mutations = 0
        self.explicit_seen_uids = []
        self.uid_last = False

    def add_message(
        self,
        uid,
        from_header,
        subject_header,
        date_header,
        body,
        seen=False,
        extra_headers="",
        part_mime="",
    ):
        self.messages[str(uid)] = {
            "uid": str(uid),
            "headers": (
                f"From: {from_header}\r\n"
                f"Subject: {subject_header}\r\n"
                f"Date: {date_header}\r\n"
                f"{extra_headers}"
                "\r\n"
            ).encode("utf-8"),
            "mime": part_mime.encode("utf-8"),
            "body": body.encode("utf-8"),
            "seen": seen,
        }


class MockImapServer:
    def __init__(self, state, ssl_context=None, starttls_context=None):
        self.state = state
        self.ssl_context = ssl_context
        self.starttls_context = starttls_context
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.port = self.sock.getsockname()[1]
        self.sock.listen(8)
        self.sock.settimeout(0.1)
        self.stop_event = threading.Event()
        self.thread = threading.Thread(target=self._accept_loop, daemon=True)
        self.thread.start()

    def _accept_loop(self):
        while not self.stop_event.is_set():
            try:
                client, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=self._handle_client, args=(client,), daemon=True).start()

    def _handle_client(self, raw_sock):
        conn = raw_sock
        try:
            if self.ssl_context is not None:
                conn = self.ssl_context.wrap_socket(conn, server_side=True)
            conn.settimeout(5.0)
            rfile = conn.makefile("rb")
            wfile = conn.makefile("wb")
            wfile.write(b"* OK Mock IMAP4rev1 ready\r\n")
            wfile.flush()
            readonly = False

            while True:
                line = rfile.readline()
                if not line:
                    break
                text = line.decode("utf-8", errors="replace").strip()
                if not text:
                    continue
                parts = text.split(" ", 2)
                tag = parts[0]
                cmd = parts[1].upper() if len(parts) > 1 else ""
                rest = parts[2] if len(parts) > 2 else ""
                self.state.commands.append((cmd, rest))

                if cmd == "CAPABILITY":
                    caps = "IMAP4rev1"
                    if self.starttls_context is not None:
                        caps += " STARTTLS"
                    wfile.write(f"* CAPABILITY {caps}\r\n{tag} OK CAPABILITY completed\r\n".encode("ascii"))
                    wfile.flush()
                elif cmd == "STARTTLS" and self.starttls_context is not None:
                    wfile.write(f"{tag} OK Begin TLS negotiation\r\n".encode("ascii"))
                    wfile.flush()
                    rfile.close()
                    wfile.close()
                    conn = self.starttls_context.wrap_socket(conn, server_side=True)
                    rfile = conn.makefile("rb")
                    wfile = conn.makefile("wb")
                elif cmd == "LOGIN":
                    tokens = rest.split(" ", 1)
                    user = tokens[0].strip('"')
                    pwd = tokens[1].strip('"') if len(tokens) > 1 else ""
                    if user == self.state.username and pwd == self.state.password:
                        wfile.write(f"{tag} OK LOGIN completed\r\n".encode("ascii"))
                    else:
                        wfile.write(f"{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n".encode("ascii"))
                    wfile.flush()
                elif cmd == "EXAMINE":
                    readonly = True
                    count = len(self.state.messages)
                    wfile.write(
                        f"* {count} EXISTS\r\n{tag} OK [READ-ONLY] EXAMINE completed\r\n".encode("ascii")
                    )
                    wfile.flush()
                elif cmd == "SELECT":
                    readonly = False
                    count = len(self.state.messages)
                    wfile.write(
                        f"* {count} EXISTS\r\n{tag} OK [READ-WRITE] SELECT completed\r\n".encode("ascii")
                    )
                    wfile.flush()
                elif cmd == "UID":
                    sub = rest.split(" ", 1)
                    subcmd = sub[0].upper()
                    subrest = sub[1] if len(sub) > 1 else ""
                    if subcmd == "SEARCH":
                        unseen = sorted(
                            (m["uid"] for m in self.state.messages.values() if not m["seen"]),
                            key=int,
                        )
                        wfile.write(
                            f"* SEARCH {' '.join(unseen)}\r\n{tag} OK UID SEARCH completed\r\n".encode("ascii")
                        )
                        wfile.flush()
                    elif subcmd == "FETCH":
                        uid_list_str, fetch_spec = subrest.split(" ", 1)
                        upper_spec = fetch_spec.upper()
                        if "BODY[" in upper_spec and "BODY.PEEK[" not in upper_spec:
                            self.state.implicit_seen_mutations += 1
                        if "BODY.PEEK[TEXT]" in upper_spec:
                            raise AssertionError("Helper must fetch BODY.PEEK[1], not raw BODY.PEEK[TEXT]")
                        requested = [u for u in uid_list_str.split(",") if u in self.state.messages]
                        for seq, uid in enumerate(requested, start=1):
                            msg = self.state.messages[uid]
                            headers = msg["headers"]
                            mime = msg["mime"]
                            body = msg["body"][:512]
                            parts = (
                                f"BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{len(headers)}}}\r\n".encode("ascii")
                                + headers
                                + f" BODY[1.MIME] {{{len(mime)}}}\r\n".encode("ascii")
                                + mime
                                + f" BODY[1]<0> {{{len(body)}}}\r\n".encode("ascii")
                                + body
                            )
                            if self.state.uid_last:
                                chunk = f"* {seq} FETCH (".encode("ascii") + parts + f" UID {uid})\r\n".encode("ascii")
                            else:
                                chunk = f"* {seq} FETCH (UID {uid} ".encode("ascii") + parts + b")\r\n"
                            wfile.write(chunk)
                        wfile.write(f"{tag} OK UID FETCH completed\r\n".encode("ascii"))
                        wfile.flush()
                    elif subcmd == "STORE":
                        if readonly:
                            wfile.write(f"{tag} NO Mailbox is read-only\r\n".encode("ascii"))
                        else:
                            uid_match = re.match(r"(\d+)\s+\+FLAGS\.SILENT\s+\(\\Seen\)", subrest, re.IGNORECASE)
                            if uid_match and uid_match.group(1) in self.state.messages:
                                uid = uid_match.group(1)
                                self.state.messages[uid]["seen"] = True
                                self.state.explicit_seen_uids.append(uid)
                                wfile.write(f"{tag} OK UID STORE completed\r\n".encode("ascii"))
                            else:
                                wfile.write(f"{tag} NO UID STORE failed\r\n".encode("ascii"))
                        wfile.flush()
                    else:
                        wfile.write(f"{tag} BAD Unsupported UID command\r\n".encode("ascii"))
                        wfile.flush()
                elif cmd == "LOGOUT":
                    wfile.write(f"* BYE Mock IMAP closing\r\n{tag} OK LOGOUT completed\r\n".encode("ascii"))
                    wfile.flush()
                    break
                else:
                    wfile.write(f"{tag} BAD Unsupported command\r\n".encode("ascii"))
                    wfile.flush()
        except Exception:
            pass
        finally:
            try:
                conn.close()
            except Exception:
                pass

    def close(self):
        self.stop_event.set()
        try:
            self.sock.close()
        except Exception:
            pass
        self.thread.join(timeout=1.0)


def generate_localhost_cert(directory):
    if not shutil.which("openssl"):
        return None, None
    cert = directory / "cert.pem"
    key = directory / "key.pem"
    result = subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            str(key),
            "-out",
            str(cert),
            "-days",
            "1",
            "-nodes",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1,DNS:localhost",
        ],
        capture_output=True,
        check=False,
    )
    if result.returncode != 0:
        return None, None
    return cert, key


class ImapHelperTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name)
        self.config_file = self.home / "mail-imap.json"
        self.state = MockImapState()
        self.state.add_message(
            10,
            "=?UTF-8?B?Q2xhcmEgS8O2aGxlcg==?= <clara@example.test>",
            "=?UTF-8?Q?Caf=C3=A9_meeting?=",
            "Sun, 15 Nov 2026 10:30:00 +0000",
            "  First line\r\n\tSecond line  ",
        )
        self.state.add_message(
            25,
            "Build Bot <bot@example.test>",
            "Nightly build green",
            "Sun, 15 Nov 2026 12:00:00 +0000",
            "All checks passed.",
        )
        self.mock = MockImapServer(self.state)
        self.addCleanup(self.mock.close)

        zenity = self.home / "zenity"
        zenity.write_text(FAKE_DIALOG, encoding="utf-8")
        zenity.chmod(zenity.stat().st_mode | stat.S_IXUSR)

        self.write_config({
            "host": "127.0.0.1",
            "port": self.mock.port,
            "security": "plain",
            "username": self.state.username,
            "provider": "Proton",
        })

    def write_config(self, payload):
        self.config_file.write_text(json.dumps(payload), encoding="utf-8")

    def run_helper(self, verb, request=None, fake_pass="imap-secret-pass", config_path=None):
        env = dict(
            os.environ,
            PATH=f"{self.home}:{os.environ.get('PATH', '')}",
            CANOPY_MAIL_IMAP_CONFIG=str(config_path if config_path is not None else self.config_file),
            FAKE_PASS=fake_pass,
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

    def test_check_uses_examine_and_body_peek_and_decodes_rfc2047(self):
        answer = self.run_helper("check", {"state": self.state.password})
        self.assertEqual(answer["provider"], "Proton")
        self.assertEqual(answer["capabilities"], {"markRead": True})
        account = answer["accounts"][0]
        self.assertEqual(account["address"], "sam@imap.example")
        self.assertEqual(account["unread"], 2)
        self.assertIsNone(account["inbox"])

        newest, older = account["messages"]
        self.assertEqual(newest["id"], "25")
        self.assertEqual(newest["from"], "Build Bot")
        self.assertEqual(newest["fromAddress"], "bot@example.test")
        self.assertEqual(newest["subject"], "Nightly build green")
        self.assertIsNone(newest["link"])

        self.assertEqual(older["id"], "10")
        self.assertEqual(older["from"], "Clara Köhler")
        self.assertEqual(older["fromAddress"], "clara@example.test")
        self.assertEqual(older["subject"], "Café meeting")
        self.assertEqual(older["snippet"], "First line Second line")
        self.assertEqual(older["issued"], 1794738600000)

        commands = [cmd for cmd, _ in self.state.commands]
        self.assertIn("EXAMINE", commands)
        self.assertNotIn("SELECT", commands)
        self.assertEqual(self.state.implicit_seen_mutations, 0)
        self.assertFalse(self.state.messages["10"]["seen"])
        self.assertFalse(self.state.messages["25"]["seen"])

    def test_newest_twenty_ordering_and_total_count(self):
        self.state.messages.clear()
        for uid in range(1, 26):
            self.state.add_message(
                uid,
                f"Sender {uid} <s{uid}@example.test>",
                f"Message {uid}",
                "Sun, 15 Nov 2026 12:00:00 +0000",
                f"Body {uid}",
            )
        answer = self.run_helper("check", {"state": self.state.password})
        account = answer["accounts"][0]
        self.assertEqual(account["unread"], 25)
        self.assertEqual(len(account["messages"]), 20)
        self.assertEqual([m["id"] for m in account["messages"]], [str(u) for u in range(25, 5, -1)])

    def test_mark_read_uses_select_and_uid_store_seen(self):
        self.assertEqual(
            self.run_helper("mark_read", {"state": self.state.password, "id": "25"}),
            {},
        )
        self.assertEqual(self.state.explicit_seen_uids, ["25"])
        self.assertTrue(self.state.messages["25"]["seen"])
        after = self.run_helper("check", {"state": self.state.password})
        self.assertEqual(after["accounts"][0]["unread"], 1)
        self.assertEqual([m["id"] for m in after["accounts"][0]["messages"]], ["10"])

    def test_auth_failure_or_missing_password_returns_locked(self):
        self.assertEqual(
            self.run_helper("check", {"state": None}),
            {"locked": True, "provider": "Proton"},
        )
        self.assertEqual(
            self.run_helper("check", {"state": "wrong"}),
            {"locked": True, "provider": "Proton"},
        )
        self.assertEqual(
            self.run_helper("mark_read", {"state": "wrong", "id": "25"}),
            {"locked": True, "provider": "Proton"},
        )

    def test_plain_security_rejected_for_remote_host(self):
        self.write_config({
            "host": "imap.example.com",
            "security": "plain",
            "username": self.state.username,
        })
        answer = self.run_helper("check", {"state": self.state.password})
        self.assertIn("localhost", answer["error"])

    def test_unlock_via_zenity_writes_no_password_to_disk(self):
        before = set(self.home.rglob("*"))
        self.assertEqual(
            self.run_helper("unlock", {"state": None}, fake_pass="ephemeral-pass-42"),
            {"state": "ephemeral-pass-42"},
        )
        self.assertEqual(
            self.run_helper("unlock", {"state": None}, fake_pass="cancel"),
            {"cancelled": True},
        )
        after = set(self.home.rglob("*"))
        self.assertEqual(before, after)
        for path in after:
            if path.is_file():
                self.assertNotIn("ephemeral-pass-42", path.read_text(encoding="utf-8", errors="ignore"))

    def test_tls_and_starttls_with_custom_ca_file(self):
        cert, key = generate_localhost_cert(self.home)
        if cert is None:
            self.skipTest("openssl not installed")

        server_ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server_ctx.load_cert_chain(certfile=str(cert), keyfile=str(key))

        tls_server = MockImapServer(self.state, ssl_context=server_ctx)
        self.addCleanup(tls_server.close)
        self.write_config({
            "host": "127.0.0.1",
            "port": tls_server.port,
            "security": "tls",
            "username": self.state.username,
            "ca_file": str(cert),
            "inbox_url": "https://mail.example.test/",
        })
        tls_answer = self.run_helper("check", {"state": self.state.password})
        self.assertEqual(tls_answer["accounts"][0]["unread"], 2)
        self.assertEqual(tls_answer["accounts"][0]["inbox"], "https://mail.example.test/")

        starttls_server = MockImapServer(self.state, starttls_context=server_ctx)
        self.addCleanup(starttls_server.close)
        self.write_config({
            "host": "127.0.0.1",
            "port": starttls_server.port,
            "security": "starttls",
            "username": self.state.username,
            "ca_file": str(cert),
        })
        starttls_answer = self.run_helper("check", {"state": self.state.password})
        self.assertEqual(starttls_answer["accounts"][0]["unread"], 2)

    def test_decodes_multipart_quoted_printable_base64_and_trailing_uid(self):
        import base64

        self.state.messages.clear()
        self.state.uid_last = True
        self.state.add_message(
            50,
            "Alice <alice@example.test>",
            "Multipart QP",
            "Sun, 15 Nov 2026 12:00:00 +0000",
            "Caf=C3=A9 meeting =\r\nat noon",
            extra_headers='Content-Type: multipart/alternative; boundary="b1"\r\n',
            part_mime='Content-Type: text/plain; charset="utf-8"\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n',
        )
        self.state.add_message(
            51,
            "Bob <bob@example.test>",
            "Base64 HTML",
            "Sun, 15 Nov 2026 12:05:00 +0000",
            base64.b64encode("<p>Hello &amp; welcome</p>".encode("utf-8")).decode("ascii"),
            part_mime="Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n",
        )
        answer = self.run_helper("check", {"state": self.state.password})
        msgs = answer["accounts"][0]["messages"]
        self.assertEqual([m["id"] for m in msgs], ["51", "50"])
        self.assertEqual(msgs[0]["snippet"], "Hello & welcome")
        self.assertEqual(msgs[1]["snippet"], "Café meeting at noon")


if __name__ == "__main__":
    unittest.main()
