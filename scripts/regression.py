"""Protocol, check and cancellation regressions. Does not contact a remote model."""
from pathlib import Path
import http.server,json,os,subprocess,sys,tempfile,threading,time
cli=str(Path(sys.argv[1]).resolve())
class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args): pass
    def do_POST(self):
        data=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.send_response(200)
        if self.path=='/api/show':
            self.end_headers()
            self.wfile.write(b'{"model_info":{}}')
            return
        self.send_header('Content-Type','text/event-stream')
        self.end_headers()
        history.append(data['messages'])
        reply=answers.pop(0) if answers else 'Finished.'
        s=reply if isinstance(reply,str) else json.dumps(reply)
        item=json.dumps(dict(choices=[dict(delta=dict(content=s),finish_reason='stop')]))
        self.wfile.write(('data: '+item+'\n\ndata: [DONE]\n\n').encode())
server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Model)
threading.Thread(target=server.serve_forever,daemon=True).start()
count=0
def run(*items,fail=False,mode='off',prompt='Retain original assignment'):
    global answers,history,count
    answers=list(items)
    history=[]
    p=subprocess.run([cli,'offline','ollama','model','-p',prompt],env={**os.environ,'HANASAND_APPROVALS':mode},capture_output=True,text=True,timeout=25)
    assert (p.returncode!=0)==fail and not answers,(p.stderr[-600:],p.stdout[-400:],answers)
    count+=1
    return history[-1][-1]['content']
def create(f):
    return dict(action='create',path=f,content='created')
with tempfile.TemporaryDirectory() as d:
    os.chdir(d)
    os.environ.update(HOME=d,XDG_CONFIG_HOME=d,XDG_DATA_HOME=d,HANASAND_LOCAL_PORT=str(server.server_port),HANASAND_AUTO_UPDATE='0')
    Path('source').write_text('one\ntwo\nthree\n')
    version=subprocess.check_output([cli,'--version'],text=True).strip()
    for question in ('hvilken versjon er dette','What version am I running?'):
        run('Hanasand CLI '+version,prompt=question)
        assert len(history)==1 and history[0][-1]['content']==question
        assert 'Hanasand CLI '+version in history[0][0]['content']
        assert history[0][0]['content'].startswith('Hanasand CLI answer-only turn.')
        assert '{"action":"run"' not in history[0][0]['content']
    config=Path(d)/'.ssh'
    config.mkdir(exist_ok=True)
    (config/'config').write_text("Host unrelated-name inspur\n    HostName private-endpoint.invalid\n    User private-user\n")
    for question in ("u see the inspur server","ser du inspur serveren?"):
        run("I can see the configured alias.",prompt=question)
        assert len(history)==1 and history[0][-1]["content"]==question
        context=history[0][0]["content"]
        assert "matches a literal Host alias" in context
        assert all(s not in context for s in ("unrelated-name","private-endpoint.invalid","private-user"))
    run("Public product information.",prompt="search the web for Inspur server specifications")
    assert "matches a literal Host alias" not in history[0][0]["content"]
    run(create("should-not-exist"),"Explanation only.",prompt="Just explain why this failed.")
    assert len(history)==2 and not Path("should-not-exist").exists()
    for prompt in ("nei", "cancel", "yes please"):
        run(create("unsafe-action"), "Stopped or clarified.", prompt=prompt)
        assert len(history)==2 and not Path("unsafe-action").exists()
    read=dict(action='read',path='source')
    assert 'three' in run("I'll read the file first.\n"+json.dumps(read))
    run(json.dumps(create('one'))+json.dumps(create('two')))
    assert Path('one').read_text()==Path('two').read_text()=='created'
    run('<tool_use>{"tool":"file_write","arguments":{"path":"three","content":"test"}}</tool_use>')
    assert Path('three').read_text()=='test'
    run([create('four'),dict(action='edit',path='four',old='created',content='new')])
    assert Path('four').read_text()=='new'
    run(json.dumps(create('never'))+'{"action":"invalid"}','No changes',fail=True)
    assert not Path('never').exists()
    run('<tools/>',create('five'))
    assert Path('five').exists()
    plan=dict(action='plan',steps=['read'],done=0)
    run(plan,dict(action='read',path='absent'),read,'Incomplete',dict(plan,done=1),'Done')
    assert any('unfinished' in m[-1]['content'] for m in history)
    assert all('Retain original assignment' in m[0]['content'] for m in history[1:])
    assert '2: two' in run(dict(read,path='source:2',limit=1))
    assert '1: one' in run(dict(read,offset=1,limit=1))
    run(dict(action='run',command='exit 3'),read,'done',fail=True)
    run(create('denied'),fail=True,mode='readonly')
    assert not Path('denied').exists()
    run(dict(action='run',command='touch denied'),fail=True,mode='on')
    assert not Path('denied').exists()
    out=run(dict(action='run',command="python3 -c 'print(\"prefix\"+\"x\"*24000+\"suffix\")'"))
    assert 'prefix' in out and 'suffix' in out and 'Full output:' in out
    run(dict(action='run',command='(sleep 2; touch late) | cat',timeout=1),fail=True)
    time.sleep(1.4)
    assert not Path('late').exists()
    Path('empty').touch()
    run(dict(action='edit',path='empty',old='',content='filled'))
    assert Path('empty').read_text()=='filled'
    run(read,read,read,create('alternate'))
    assert Path('alternate').exists() and any('Repeated action skipped' in m[-1]['content'] for m in history)
    once=dict(action="run",command="echo once >> once.log",timeout=4)
    run(once,read,dict(once,timeout=8),"Completed once.")
    assert Path("once.log").read_text().splitlines()==["once"]
    assert "already took effect" in history[-1][-1]["content"]
    run("I created a file",create('evidence'))
    assert Path('evidence').exists()
    import signal
    answers=[dict(action='run',command='touch started; (sleep 2; touch orphan) | cat')]
    history=[]
    with subprocess.Popen([cli,'offline','ollama','model','-p','Interrupt test'],stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
        for _ in range(100):
            if Path('started').exists(): break
            time.sleep(.05)
        proc.send_signal(signal.SIGINT)
        proc.communicate(timeout=5)
        assert Path('started').exists() and proc.returncode
    time.sleep(2.1)
    assert not Path('orphan').exists()
    count+=1
    print(count,'loopback cases passed')
server.shutdown()
