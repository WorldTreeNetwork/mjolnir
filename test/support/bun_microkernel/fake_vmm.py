"""Test double for Cloud Hypervisor in the env handoff tests.

argv: api_socket listen_path out_file delay_ms [mode]

Serves api_socket (so the helper can read this process as its peer), then,
once listen_path exists and delay_ms has passed, connects to it the way
Cloud Hypervisor does for a guest dialing CID 2 port 5100, reads to EOF and
writes the bytes as hex to out_file. mode "noconnect" never connects;
mode "exit" exits right after the listener appears.
"""
import os, socket, sys, threading, time

api, listen, out, delay = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
mode = sys.argv[5] if len(sys.argv) > 5 else "connect"
srv = socket.socket(socket.AF_UNIX)
srv.bind(api)
srv.listen(8)

def serve():
    while True:
        c, _ = srv.accept()
        c.close()

threading.Thread(target=serve, daemon=True).start()
for _ in range(1000):
    if os.path.exists(listen):
        break
    time.sleep(0.01)
time.sleep(delay / 1000.0)
if mode == "exit":
    os._exit(0)
if mode == "noconnect":
    time.sleep(30)
    sys.exit(0)
c = socket.socket(socket.AF_UNIX)
c.connect(listen)
data = b""
while True:
    chunk = c.recv(65536)
    if not chunk:
        break
    data += chunk
with open(out, "w") as f:
    f.write(data.hex())
time.sleep(30)
