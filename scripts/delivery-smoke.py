"""Unix integration test with Git, a Chromium browser and a loopback model. Pass the CLI path as the first argument."""
import pty, fcntl, termios, struct, select, os, time, sys
exe = os.path.abspath(sys.argv[1])
os.environ['HANASAND_AUTO_UPDATE'] = '0'

def launch(*args):
    global pid, fd
    pid, fd = pty.fork()
    if not pid:
        os.execv(exe, [exe, *args])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 100, 0, 0))
    return until()

def until(mark=b'\x1b[3G', timeout=40):
    buf = b''
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if select.select([fd], [], [], 0.15)[0]:
            try:
                r = os.read(fd, 65536)
            except OSError:
                break
            if not r:
                break
            buf += r
            if mark in buf:
                return buf
    raise RuntimeError(buf[-250:])

def command(s, mark=b'\x1b[3G', timeout=40):
    os.write(fd, s.encode() + b'\r')
    return until(mark, timeout)
import tempfile, threading, http.server, os, sys, subprocess, json, zipfile, time
from pathlib import Path
requests = []

class Model(http.server.BaseHTTPRequestHandler):

    def log_message(self, *a):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.send_response(200)
        if self.path == '/api/show':
            self.end_headers()
            self.wfile.write(b'{"model_info":{}}')
            return
        msgs = data['messages']
        requests.append(msgs)
        if 'Independently review' in msgs[0]['content']:
            ans = {'issues': []}
        elif 'CLI owns deployment' in msgs[0]['content']:
            if not Path('one.ts').exists():
                ans = dict(action='create', path='one.ts', content='export const a=1;\n')
            elif not Path('two.ts').exists():
                ans = dict(action='create', path='two.ts', content='export const b=2;\n')
            else:
                ans = dict(action='ready')
        else:
            ans = 'received'
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        text = ans if type(ans) == str else json.dumps(ans)
        e = json.dumps(dict(choices=[dict(delta=dict(content=text), finish_reason='stop')]))
        self.wfile.write(('data: ' + e + '\n\ndata: [DONE]\n\n').encode())
with tempfile.TemporaryDirectory() as d:
    os.environ.update(HOME=d, XDG_CONFIG_HOME=d, XDG_DATA_HOME=d, NO_COLOR='1')
    root = Path(d, 'repo')
    root.mkdir()
    os.chdir(root)
    subprocess.run(['git', 'init', '-q'], check=True)
    for f, body in [('core.ts', 'export const x=42'), ('lib.ts', "import './core'"), ('view.ts', "import './lib'")]:
        Path(f).write_text(body)
    subprocess.run(['git', 'add', '.'], check=True)
    subprocess.run(['git', '-c', 'user.name=test', '-c', 'user.email=test@example.org', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'base'], check=True)
    for fname, part, xml in [('doc file.docx', 'word/document.xml', '<w:p><w:t>DocExample</w:t></w:p>'), ('notes.odt', 'content.xml', '<text:p>OpenExample</text:p>')]:
        with zipfile.ZipFile(fname, 'w', zipfile.ZIP_DEFLATED) as z:
            z.writestr(part, xml)
    Path('index.html').write_text('<meta name="viewport" content="width=device-width"><title>Fixture</title><h1>Fixture</h1><script>console.error("sentinel");fetch("/missing?key=secret123")</script>')
    model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Model)
    site = http.server.ThreadingHTTPServer(('127.0.0.1', 0), http.server.SimpleHTTPRequestHandler)
    os.environ['HANASAND_LOCAL_PORT'] = str(model.server_port)
    boot = launch('offline', 'ollama', 'sample')
    for srv in [model, site]:
        threading.Thread(target=srv.serve_forever, daemon=True).start()

    def send(s, expected):
        r = command(s, timeout=80)
        assert expected.encode() in r, (s, r[-500:])
        print(s[:15], expected, flush=True)
        return r
    try:
        assert subprocess.check_output([exe, '--version']).strip() in boot, boot[-320:]
        send('impact core.ts', 'view.ts')
        send('bench echo test', 'Median')
        send('bench echo test', 'vs last')
        send('web open http://127.0.0.1:%d/' % site.server_port, 'Fixture')
        r = send('web network errors', '/missing')
        assert b'secret123' not in r
        send('web diagnose', 'sentinel')
        send('web close', 'Closed')
        send('/attach "doc file.docx" ; notes.odt | inspect', 'received')
        assert all((x in str(requests[-1][-1]) for x in ('DocExample', 'OpenExample'))), requests[-1][-1]
        send('ship add staging ' + json.dumps(dict(build='test -f one.ts && test -f two.ts', test='echo test >> gates', review='echo review >> gates', deploy='echo released > release-status', verify='echo probe >> checks && grep -q released release-status', rollback='echo rollback > release-status')), 'Saved')
        send('deliver staging | implement the two modules', '3 health checks passed')
        assert Path('checks').read_text().count('probe') == 4
        assert Path('release-status').read_text().strip() == 'released'
        assert any(('Independently review' in req[0]['content'] for req in requests))
        assert Path('gates').read_text().splitlines()==['test','review']
        Path('release-status').unlink()
        send('ship check staging','deployment skipped')
        assert not Path('release-status').exists()
        assert Path('gates').read_text().splitlines()==['test','review']*2
        assert Path('checks').read_text().count('probe')==4
        print('Independent review, delivery, monitoring and local preflight passed')
    finally:
        os.write(fd, b'/exit\r')
        time.sleep(0.5)
        os.waitpid(pid, os.WNOHANG)
        os.close(fd)
        site.shutdown()
        model.shutdown()
