"""Loopback model regression. Run python3 scripts/smoke.py PATH_TO_CLI."""
import os, pty, fcntl, termios, struct, tempfile, select, time, sys
from pathlib import Path
exe = str(Path(sys.argv[1]).resolve())
import http.server, json, multiprocessing

class H(http.server.BaseHTTPRequestHandler):

    def log_message(self, *args):
        pass

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert 'Authorization' not in self.headers
        assert req['model'] == 'sample'
        self.send_response(200)
        if self.path == '/api/show':
            self.send_header('Content-Type', 'application/json')
            self.end_headers()
            self.wfile.write(b'{"model_info":{}}')
            return
        assert self.path == '/v1/chat/completions' and req['stream']
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        if len(req['messages']) == 2:
            chunks = ['{"action":"read",', '"path":"ADD.md"}']
        else:
            assert 'Offline chat' in req['messages'][-1]['content']
            chunks = ['fixture ', 'passed']
        for s in chunks:
            self.wfile.write(b'data: ' + json.dumps(dict(choices=[dict(delta=dict(content=s))])).encode() + b'\n\n')
            self.wfile.flush()
            time.sleep(0.15)
        self.wfile.write(b'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')

def run(engine, port):
    with tempfile.TemporaryDirectory() as d:
        Path(d, 'ADD.md').write_text('Offline chat')
        import subprocess
        env = dict(os.environ, HANASAND_LOCAL_PORT=str(port), HOME=d, XDG_DATA_HOME=d, XDG_CONFIG_HOME=d, HANASAND_AUTO_UPDATE='0')
        for flags in ([], ['-p']):
            result = subprocess.run([exe, 'offline', engine, 'sample', *flags, 'read our sample'],
                                    cwd=d, env=env, capture_output=True, timeout=20, check=True)
            assert result.stdout == b'fixture passed\n', result.stdout
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(d)
            os.environ.update(HANASAND_LOCAL_PORT=str(port), HOME=d, XDG_DATA_HOME=d, XDG_CONFIG_HOME=d, HANASAND_AUTO_UPDATE='0', NO_COLOR='1')
            os.execv(exe, [exe, 'offline', engine, 'sample'])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 100, 0, 0))

        def wait_for(mark):
            end = time.monotonic() + 15
            buf = b''
            while time.monotonic() < end:
                if select.select([fd], [], [], 0.1)[0]:
                    data = os.read(fd, 65536)
                    if not data:
                        break
                    buf += data
                    if mark in buf:
                        return buf
            raise AssertionError(buf[-300:])
        try:
            assert b'Offline' in wait_for(b'\x1b[3G')
            os.write(fd, b'read our sample\r')
            response = wait_for(b'\x1b[3G')
            assert b'passed' in response, response[-350:]
            os.write(fd, b'/exit\r')
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                done, status = os.waitpid(pid, os.WNOHANG)
                if done:
                    assert status == 0, status
                    break
                if select.select([fd], [], [], 0.05)[0]:
                    try:
                        if not os.read(fd, 65536):
                            time.sleep(0.05)
                    except OSError:
                        time.sleep(0.05)
            else:
                raise AssertionError('exit timed out')
            print(engine, 'stream and tool passed')
        finally:
            os.close(fd)
if __name__ == '__main__':
    with http.server.HTTPServer(('127.0.0.1', 0), H) as server:
        process = multiprocessing.get_context('fork').Process(target=server.serve_forever)
        process.start()
        try:
            for engine in ('ollama', 'llama.cpp'):
                run(engine, server.server_port)
        finally:
            process.terminate()
            process.join()
