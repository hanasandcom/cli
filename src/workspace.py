# Sent to the selected SSH workspace over stdin, never installed.
import base64, json, os, pathlib, stat, subprocess, sys, tempfile

Path = pathlib.Path
LIMIT = 16 * 1024 * 1024
def check(ok, message):
    if not ok:
        raise ValueError(message)

def scoped(name, sync=False):
    check(name and not os.path.isabs(name) and '..' not in Path(name).parts, 'Use a relative project path')
    p = Path()
    for part in Path(name).parts:
        if sync:
            check(not part.startswith('.') and part not in ('target','node_modules','vendor','dist','build','__pycache__'), 'Excluded path')
        p = p / part
        check(not p.is_symlink(), 'Symlink refused')
    return p

def load(p):
    check(p.is_file() and p.stat().st_size <= LIMIT, 'Expected file up to 16 MiB')
    with p.open('rb') as f:
        data = f.read(LIMIT+1)
    check(len(data)<=LIMIT,'File too large')
    return data

def write(p, data, before):
    check(len(data)<=LIMIT, 'File too large')
    p.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=p.parent,delete=False) as f:
        tmp = f.name
        try:
            f.write(data)
            f.flush()
            if before is None:
                os.link(tmp,p)
            else:
                check(not p.is_symlink() and load(p)==before,'File changed')
                os.chmod(tmp,p.stat().st_mode & 0o777)
                os.replace(tmp,p)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)

def collect(p, out):
    check(len(out)<500, 'Max 500 files')
    if p.is_dir():
        for child in p.iterdir():
            try:
                scoped(str(child), True)
            except ValueError:
                continue
            collect(child,out)
    elif p.is_file():
        data=load(p)
        check(sum(len(x[1]) for x in out)+len(data)*4//3<=LIMIT*4//3,'Max 16 MiB')
        out.append([str(p),base64.b64encode(data).decode()])

def allowed(name):
    parts=Path(name).parts
    reserved={'credentials','credentials.json','session.json','secrets','auth.json','extensions.json','preferences.json','kubeconfig','netrc','passwd'}
    return all(not (x.lower() in reserved or x.lower().startswith(('id_rsa','id_ed25519','id_ecdsa','id_dsa','secret.','secrets.','credentials.')) or x.lower().endswith(('.pem','.key','.pfx','.p12','.kdbx','.jks','.env','.keystore','.token','.crt','.der'))) for x in parts)

def workspace(q):
    import hashlib
    check(os.getcwd() not in ('/',os.path.expanduser('~')),'Select an explicit project directory')
    check(Path('.git').exists(),'Open a Git root')
    scope=scoped(q['path'],True)
    def safe(name):
        p=scoped(name,True)
        check(allowed(name) and (p==scope or scope in p.parents),'Outside scope')
        return p
    if q['op']=='workspace-push':
        for name,b64,digest in q['files']:
            p=safe(name)
            check(subprocess.run(['git','check-ignore','-q','--',name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==1,'Excluded destination')
            before=load(p) if p.exists() else None
            check((hashlib.sha256(before).hexdigest() if before is not None else None)==digest,'File changed: '+name)
            write(p,base64.b64decode(b64,validate=True),before)
        return 'ok'
    data=subprocess.check_output(['git','--literal-pathspecs','ls-files','-z','--cached','--others','--exclude-standard','--',str(scope)])
    out=[]
    for name in sorted(set(data.decode().split(chr(0)))-{''}):
        try:
            p=safe(name)
        except ValueError:
            continue
        if p.is_file():
            collect(p,out)
    return out


def main(q):
    os.chdir(q['root'] or os.path.expanduser('~'))
    op=q['op']
    if op in ('workspace','workspace-push'):
        return workspace(q)
    if op=='open':
        return os.getcwd()
    if op=='run':
        with tempfile.TemporaryFile() as out:
            rc=subprocess.call(['sh','-c',q['cmd']],stdin=subprocess.DEVNULL,stdout=out,stderr=subprocess.STDOUT)
            out.seek(0)
            return 'Exit '+str(rc)+'\n'+out.read(16384).decode(errors='replace')
    if op=='push':
        changed=skipped=0
        for name,b64 in q['files']:
            p=scoped(name,True)
            data=base64.b64decode(b64)
            before=load(p) if p.exists() else None
            if data==before:
                continue
            if before is not None and not q['replace']:
                skipped+=1
                continue
            write(p,data,before)
            changed+=1
        return str(changed)+' copied · '+str(skipped)+' conflicts skipped'
    p=scoped(q['path'],op=='pull')
    if op=='pull':
        check(p.exists(),'No such path')
        out=[]
        collect(p,out)
        return out
    if op=='create':
        write(p,q['content'].encode(),None)
        return 'Created'
    if op=='delete':
        check(p.is_file(),'Expected file')
        p.unlink()
        return 'Deleted'
    data=load(p)
    if op=='read':
        return data.decode()[:16384]
    check(op=='edit','Unknown operation')
    old=q['old'].encode()
    check(old and data.count(old)==1,'Expected one match')
    write(p,data.replace(old,q['content'].encode(),1),data)
    return 'Edited'

try:
    print(json.dumps({'result':main(json.load(sys.stdin))}))
except Exception as err:
    print(json.dumps({'error':str(err)}))
