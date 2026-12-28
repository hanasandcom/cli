"""Test a missing local dependency using npm offline and a loopback model. Pass the CLI path as the first argument."""
from pathlib import Path
import tempfile, os, threading, sys, subprocess, http.server, json
exe = os.path.abspath(sys.argv[1])
turns = []

class Model(http.server.BaseHTTPRequestHandler):

    def log_message(self, *args):
        pass

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.send_response(200)
        if self.path == '/api/show':
            self.end_headers()
            self.wfile.write(b'{"model_info":{}}')
            return
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        turns.append(req['messages'][-1]['content'])
        reply = '{"action":"run","command":"npm test"}' if len(turns) == 1 else 'done'
        self.wfile.write(('data: ' + json.dumps(dict(choices=[dict(delta=dict(content=reply), finish_reason='stop')])) + '\n\ndata: [DONE]\n\n').encode())
with tempfile.TemporaryDirectory() as d:
    os.chdir(d)
    os.environ.update(HOME=d, NO_COLOR='1', XDG_CONFIG_HOME=d, XDG_DATA_HOME=d, npm_config_offline='true', npm_config_audit='false', npm_config_fund='false')
    Path('pkg').mkdir()
    Path('pkg/package.json').write_text(json.dumps(dict(name='fixturedep', version='1.0.0', main='index.js', scripts={'install': 'touch ../install-script'})))
    Path('pkg/index.js').write_text('module.exports = 1;')
    Path('package.json').write_text(json.dumps(dict(name='fixture', version='1.0.0', dependencies=dict(fixturedep='file:pkg'), scripts=dict(test='node -e "require(\'fixturedep\')"', postinstall='touch install-script'))))
    subprocess.run(['npm', 'install', '--package-lock-only', '--ignore-scripts'], check=True, timeout=15)
    assert not Path('node_modules').exists()
    model = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Model)
    os.environ['HANASAND_LOCAL_PORT'] = str(model.server_port)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    r = subprocess.run([exe, 'offline', 'ollama', 'sample', '-p', 'test the fixture'], text=True, capture_output=True, timeout=45)
    assert r.returncode == 0 and len(turns) == 2 and ('Success' in turns[-1]), (r, turns[-1][-500:])
    assert Path('node_modules/fixturedep/index.js').is_file() and (not Path('install-script').exists())
    print('Offline npm recovery and retry passed')
    model.shutdown()
