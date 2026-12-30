"""Distill expensive-turn probability from verified, retired synthetic coding traces.

Regenerate with python3 scripts/train_workload.py [--extract PATH_TO_ARCHIVES].
Only numeric shape features and the teacher output length distribution survive.
"""
from pathlib import Path
import json
import math
import re
import sys

base = Path(__file__).resolve().parent
data = base/'workload-samples.json'

def features(text):
    return [len(text.encode()),len(text.split()),text.count('.'),text.count(','),
            text.count('('),text.count('_'),text.count('/'),text.count('\n'),
            sum(c.isdigit() for c in text),text.count(' and ')]

def extract(root):
    sys.argv = ["inference.py",str(root/'out164/cli-releases/0.1.164/hanasand-linux-arm64')]
    import inference
    samples=[]
    for name,(question,_,_) in sorted(inference.cases.items()):
        lengths=[]
        for version in range(140,168):
            d=root/f'out{version}/acceptance/0.1.{version}'
            file=d/(name+'.log')
            if not file.exists() or not (d/'metrics.jsonl').exists(): continue
            records=map(json.loads,(d/'metrics.jsonl').read_text().splitlines())
            if not any(r['case']==name and r['passed'] and not r['false_success'] for r in records):continue
            output=sum(map(int,re.findall(r'(?m)^INFERENCE \d+ (\d+)',file.read_text())))
            if output: lengths.append(output)
        if len(lengths)>=3:
            samples.append([features(question),len(lengths),sum(n>=1000 for n in lengths)])
    data.write_text(json.dumps(samples, separators=(',',':'))+'\n')

def fit(rows):
    n=len(rows[0][0])
    scale=[max(1,max(row[0][i] for row in rows)) for i in range(n)]
    weights=[0.]*(n+1)
    for _ in range(500):
        gradient=[0.]*(n+1)
        for vector,total,heavy in rows:
            x=[1.]+[a/b for a,b in zip(vector,scale)]
            prediction=1/(1+math.exp(-sum(a*b for a,b in zip(weights,x))))
            for i,v in enumerate(x):
                gradient[i]+=(prediction-heavy/total)*v
        weights=[w-0.8*(g/len(rows)+(0.008*w if i else 0)) for i,(w,g) in enumerate(zip(weights,gradient))]
    return [v/k for v,k in zip(weights,[1]+scale)]

def loss(model,rows):
    return sum((1/(1+math.exp(-sum(a*b for a,b in zip(model,[1]+x))))-k/n)**2 for x,n,k in rows)

if __name__=='__main__':
    if len(sys.argv)==3 and sys.argv[1]=='--extract':
        extract(Path(sys.argv[2]).resolve())
    rows=json.loads(data.read_text())
    errors=[0.,0.]
    for fold in range(5):
        train=[r for i,r in enumerate(rows) if i%5!=fold]
        test=rows[fold::5]
        avg=sum(k/n for _,n,k in train)/len(train)
        errors[0]+=loss([math.log(avg/(1-avg))],test)
        errors[1]+=loss(fit(train),test)
    print(len(rows),sum(r[1] for r in rows),[round(x/len(rows),4) for x in errors])
    if errors[1]>=errors[0]: raise SystemExit('No held-out gain over constant prediction')
    (base.parent/'src/workload.json').write_text(json.dumps(fit(rows))+'\n')
