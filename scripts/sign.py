"""Sign the final CLI release after native tests. Never copy signing keys to the website."""
import hashlib,json,subprocess,sys,base64
from pathlib import Path
root=Path(__file__).resolve().parents[1]
out=Path(sys.argv[1]).resolve()
file=out/'cli-releases/latest.json'
doc=json.loads(file.read_bytes())
version=doc['version']
verified=json.loads((out/'native-verified.json').read_bytes())[version]
if tuple(map(int,version.split("."))) >= (0,1,116):
    subprocess.run([sys.executable,"-B",str(root/"scripts/reliability.py"),str(out),version,"--verify"],check=True)
for name,asset in doc['assets'].items():
    data=(file.parent/version/name).read_bytes()
    digest=hashlib.sha256(data).hexdigest()
    if asset!={'sha256':digest,'size':len(data)} or digest!=verified[name]:
        raise ValueError('Unverified binary: '+name)
doc['installers']={name:hashlib.sha256((out/name).read_bytes()).hexdigest() for name in ('install.sh','install.ps1','hanasand-cli.tar.gz')}
doc.pop('signature',None)
raw=json.dumps(doc,sort_keys=True,ensure_ascii=False,separators=(',',':')).encode()
pub=(root/'release.pub').read_text().strip()
sig=subprocess.check_output(['swift',str(root/'scripts/release-key.swift'),'sign',pub],input=b'Hanasand CLI release v1\n'+raw).strip()
if len(base64.b64decode(sig,validate=True))!=64: raise ValueError('Invalid signature')
temp=file.with_suffix('.signed')
temp.write_bytes(raw[:-1]+b',"signature":"'+sig+b'"}\n')
temp.replace(file)
print('Signed',version)
