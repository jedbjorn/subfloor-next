"""Verify installed Claude Code session reuse against an isolated Messages fixture."""
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
from threading import Thread
import uuid


class Messages(BaseHTTPRequestHandler):
    def log_message(self,*_):
        pass

    def do_POST(self):
        if self.path.split('?')[0]!='/v1/messages':
            self.send_error(404)
            return
        body=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.server.requests.append(body)
        msg={'id':'msg_01','type':'message','role':'assistant','model':body['model'],'content':[],
             'stop_reason':None,'stop_sequence':None,'usage':{'input_tokens':22,'output_tokens':0}}
        events=[
            ('message_start',{'message':msg}),
            ('content_block_start',{'index':0,'content_block':{'type':'text','text':''}}),
            ('content_block_delta',{'index':0,'delta':{'type':'text_delta','text':'Sample finished.'}}),
            ('content_block_stop',{'index':0}),
            ('message_delta',{'delta':{'stop_reason':'end_turn','stop_sequence':None},'usage':{'output_tokens':3}}),
            ('message_stop',{})]
        payload=''.join(f'event: {key}\ndata: {json.dumps(dict(data,type=key))}\n\n' for key,data in events).encode()
        self.send_response(200)
        self.send_header('Content-Type','text/event-stream')
        self.send_header('Content-Length',str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def exercise(root,server,exe):
    folder=root/'work'
    folder.mkdir()
    home=root/'home'
    home.mkdir(mode=0o700)
    env={'PATH':'/usr/bin:/bin','HOME':str(home),'CLAUDE_CONFIG_DIR':str(home/'.claude'),
         'ANTHROPIC_BASE_URL':f'http://127.0.0.1:{server.server_port}',
         'ANTHROPIC_API_KEY':'disposable-test-only','CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC':'1',
         'NO_COLOR':'1','LANG':'C.UTF-8'}
    def send(text,session=None):
        args=[exe,'--print','--verbose','--output-format','stream-json','--restricted','--safe-mode',
              '--disable-slash-commands','--strict-mcp-config','--no-chrome','--settings',
              '{"disableAllHooks":true,"autoMemoryEnabled":false}', '--tools','Read,Glob,Grep',
              '--permission-mode','dontAsk','--permission-prompts','none','--model=sonnet','--effort=medium']
        if session:
            args+=['--resume',session]
        turn=subprocess.run(args,input=text,capture_output=True,text=True,cwd=folder,env=env,timeout=35)
        events=[json.loads(line) for line in turn.stdout.splitlines()]
        results=[e for e in events if e.get('type')=='result' and e.get('num_turns')]
        assert turn.returncode==0 and results, (turn.stderr[-500:],turn.stdout[-500:])
        assert results[-1]['result']=='Sample finished.'
        return str(uuid.UUID(results[-1]['session_id']))

    initial=send('Subfloor boot marker 12894.\nCurrent operator request:\nTest first message.')
    assert send('Current operator request:\nTest next message.',initial)==initial
    first,second=[r for r in server.requests if 'Subfloor boot marker' in json.dumps(r['messages'])]
    assert first['tools']==second['tools']
    assert json.dumps(second['messages']).count('Subfloor boot marker')==1
    assert 'Test next message.' in json.dumps(second['messages'][-1])
    assert 'Sample finished.' in json.dumps(second['messages'][:-1])
    print("✓ Claude Code resumed the same session with its prior answer, one boot marker and the next message")


if __name__=='__main__':
    if len(sys.argv)==1:
        exe=shutil.which(os.environ.get('SF_CLAUDE','claude'))
        if not exe:
            sys.exit('Install Claude Code or set SF_CLAUDE')
        os.execvp('unshare',['unshare','--user','--map-root-user','--net','--',sys.executable,'-I',__file__,exe])
    if socket.if_nameindex()!=[(1,'lo')]:
        sys.exit('Expected a loopback-only test network')
    subprocess.run(['ip','link','set','lo','up'],check=True)
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(('127.0.0.1',0),Messages) as server:
        server.requests=[]
        Thread(target=server.serve_forever,daemon=True).start()
        try:
            exercise(Path(tmp),server,sys.argv[1])
        finally:
            server.shutdown()
