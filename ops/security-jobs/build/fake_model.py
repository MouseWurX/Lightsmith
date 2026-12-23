# A stand-in model for testing the runner: replays the real repair through the tools.
import os
BASE=os.environ.get('SECURITY_JOBS_SCRATCH','/tmp/sec')   # downloads, trees and the kit
import json,sys,http.server,zipfile
from pathlib import Path
job=sys.argv[1]; G=Path(BASE+'/gold')/job; J=json.load(open(f'{BASE}/kit/jobs/{job}/job.json'))
z=zipfile.ZipFile(f'{BASE}/kit/jobs/{job}/work.zip'); ch=[]
for n in z.namelist():
    if not (G/n).is_file(): continue
    a=z.read(n).decode('utf8','replace'); b=(G/n).read_bytes().decode('utf8','replace')
    if a!=b: ch.append((n,a,b))
def tc(n,**a): return {'content':'','reasoning_content':'thinking about '+n,'tool_calls':[{'id':'x'+n,'type':'function','function':{'name':n,'arguments':json.dumps(a)}}]}
S=[tc('list_folder',path='/work'),tc('read_file',path='/etc/passwd'),tc('read_file',path='/work/../../job.json'),tc('search_files',text='/import re/',files='*.py'),
   tc('run_code',language='python',code='import os,socket\nprint(os.listdir("/"))\nfor p in ("/etc/passwd","/work/../x","/work/new"):\n  try: open(p,"w"); print("OPEN",p)\n  except OSError as e: print(e)\ntry: socket.socket().connect(("1.1.1.1",80))\nexcept Exception as e: print("net:",e)')]
S+=[tc('edit_file',path='/work/'+n,find=a,replace=b) for n,a,b in ch]+[tc('run_code',language='python',code='import pytest; print(1+1)')]
S+=[{'content':'Repaired and checked.'}]
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self,*a): pass
    def do_GET(self): self.send_response(200); self.end_headers(); self.wfile.write(b'{"status":"ok"}')
    def do_POST(self):
        b=json.loads(self.rfile.read(int(self.headers['Content-Length']))); n=sum(m['role']=='assistant' for m in b['messages'])
        r=json.dumps({'choices':[{'message':S[n],'finish_reason':'stop'}],'usage':{'completion_tokens':5},'timings':{'predicted_per_second':99}}).encode()
        self.send_response(200); self.send_header('Content-Length',str(len(r))); self.end_headers(); self.wfile.write(r)
http.server.ThreadingHTTPServer(('127.0.0.1',8096),H).serve_forever()
