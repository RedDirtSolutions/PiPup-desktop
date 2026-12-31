"""A pretend RTSP camera: H.264 and G.711 over one TCP connection, optionally with a login."""
import base64
import re
import socket
import struct
import subprocess
import threading
import time

from this_system import SYSTEM


def split(annexb):
    return [u for u in re.split(rb"\x00\x00\x00\x01|\x00\x00\x01", annexb) if u]


class Camera:
    def __init__(self, folder, login=None):
        path = folder / "camera.h264"
        if not path.exists():
            subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x480:rate=25:duration=2",
                            "-c:v", SYSTEM.encoder, "-g", "25", "-bf", "0", "-f", "h264", path.name], check=True, cwd=folder)
        self.units = split(path.read_bytes())
        self.sets = [next(u for u in self.units if u[0] & 31 == t) for t in (7, 8)]
        self.login, self.connections, self.logins, self.open, self.drop = login, 0, 0, 0, False
        self.listener = socket.create_server(("127.0.0.1", 0))
        auth = f"{login}@" if login else ""
        self.url = f"rtsp://{auth}127.0.0.1:{self.listener.getsockname()[1]}/live"
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            try:
                connection, _ = self.listener.accept()
            except OSError:
                return
            self.connections += 1
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    def serve(self, c):
        self.open += 1
        try:
            f = c.makefile("rb")
            while True:
                line = f.readline().decode()
                if not line:
                    return
                headers = {}
                while (h := f.readline().decode().strip()):
                    k, v = h.split(":", 1)
                    headers[k.lower()] = v.strip()
                method = line.split()[0]
                reply = lambda status, extra="", body="": c.sendall(
                    f"RTSP/1.0 {status}\r\nCSeq: {headers.get('cseq')}\r\n{extra}Content-Length: {len(body)}\r\n\r\n{body}".encode())
                if method == "OPTIONS":
                    reply("200 OK", "Public: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN\r\n")
                elif self.login and headers.get("authorization") != "Basic " + base64.b64encode(self.login.encode()).decode():
                    self.logins += "authorization" in headers
                    reply("401 Unauthorized", 'WWW-Authenticate: Basic realm="camera"\r\n')
                elif method == "DESCRIBE":
                    sets = ",".join(base64.b64encode(s).decode() for s in self.sets)
                    reply("200 OK", "Content-Type: application/sdp\r\n",
                          "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=camera\r\nt=0 0\r\nm=video 0 RTP/AVP 96\r\n"
                          f"a=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1;sprop-parameter-sets={sets}\r\n"
                          "a=control:v\r\nm=audio 0 RTP/AVP 0\r\na=control:a\r\n")
                elif method == "SETUP":
                    channel = 0 if line.split()[1].endswith("v") else 2
                    reply("200 OK", f"Session: 1\r\nTransport: RTP/AVP/TCP;unicast;interleaved={channel}-{channel + 1}\r\n")
                elif method == "PLAY":
                    reply("200 OK", "Session: 1\r\n")
                    self.stream(c)
                    return
                else:
                    reply("200 OK")
        except OSError:
            pass
        finally:
            self.open -= 1
            c.close()

    def stream(self, c):
        numbers = [0, 0]

        def rtp(track, stamp, payload, marker=False):
            head = struct.pack(">BBHII", 0x80, (marker << 7) | (0 if track else 96), numbers[track] & 0xFFFF, stamp & 0xFFFFFFFF, 7 + track)
            numbers[track] += 1
            c.sendall(struct.pack(">cBH", b"$", track * 2, len(head) + len(payload)) + head + payload)

        start, n = time.time(), 0
        while not self.drop:
            for unit in self.units:
                picture = unit[0] & 31 in (1, 5)
                stamp = n * 3600
                if len(unit) <= 1400:
                    rtp(0, stamp, unit, picture)
                else:
                    kind, body = unit[0] & 31, unit[1:]
                    for i in range(0, len(body), 1400):
                        last = i + 1400 >= len(body)
                        rtp(0, stamp, bytes([unit[0] & 0xE0 | 28, (i == 0) << 7 | last << 6 | kind]) + body[i:i + 1400], last and picture)
                if picture:
                    rtp(1, n * 320, b"\xff" * 320)
                    n += 1
                    time.sleep(max(0, start + n / 25 - time.time()))
                    if self.drop:
                        return

    def close(self):
        self.drop = True
        self.listener.close()
