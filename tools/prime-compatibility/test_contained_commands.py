"""Focused wrapper tests. Popen is always replaced: no host command is executed."""
from pathlib import Path
import base64
import contextlib
import io
import json
import os
import subprocess
import tempfile
import threading
import unittest
from unittest.mock import patch

SOURCE=Path('src-tauri/src/agent/runtime/prime/contained_commands.py')

class Child:
    def __init__(self,out=b'partial\x00\xff',err=b'warning',code=7,timeout=False):
        self.stdout=io.BytesIO(out);self.stderr=io.BytesIO(err);self.code=code;self.timeout=timeout;self.killed=False
    def wait(self,timeout):
        if self.timeout and not self.killed:raise subprocess.TimeoutExpired('managed',timeout)
        return self.code
    def kill(self):self.killed=True

class Tests(unittest.TestCase):
    def setUp(self):
        self.module={};exec(compile(SOURCE.read_text(encoding='utf-8'),str(SOURCE),'exec'),self.module)
        self.payload={'scratch':'C:/private/command-id','request':{'cwd':'C:/private','timeout_ms':1000,'command':{'kind':'Git','args':['status','--porcelain=v2','-z','--branch','--no-renames','--untracked-files=all']}}}
    def run_wrapper(self,child,command=None):
        seen=[]
        def factory(*args,**kwargs):seen.append((args,kwargs));return child
        if command:self.payload['request']['command']=command
        output=io.StringIO()
        with patch.object(subprocess,'Popen',side_effect=factory),patch('sys.executable','C:/managed/python.exe'),patch.dict(os.environ,{'GIT_DIR':'hostile','GIT_CONFIG_PARAMETERS':'hostile'}),contextlib.redirect_stdout(output):
            self.module['_helios_contained_command'](self.payload)
        return seen,[json.loads(line)for line in output.getvalue().splitlines()]
    def test_binary_partial_exit_and_git_configuration_are_preserved(self):
        seen,events=self.run_wrapper(Child())
        argv=seen[0][0][0];options=seen[0][1]
        self.assertEqual(Path(argv[0]),Path('C:/managed/git/bin/git.exe'))
        self.assertIn('core.fsmonitor=false',argv);self.assertIn('diff.external=',argv)
        self.assertNotIn('GIT_DIR',options['env']);self.assertNotIn('GIT_CONFIG_PARAMETERS',options['env'])
        self.assertEqual(options['env']['GIT_CONFIG_NOSYSTEM'],'1');self.assertFalse(options['shell'])
        self.assertEqual(Path(options['env']['GIT_CONFIG_GLOBAL']),Path('C:/managed/git/helios-empty.gitconfig'))
        output=b''.join(base64.b64decode(event['bytes'])for event in events if event.get('stream')=='stdout')
        self.assertEqual(output,b'partial\x00\xff');self.assertEqual(events[-1]['status'],7)
    def test_output_is_bounded_and_truncation_is_explicit(self):
        _,events=self.run_wrapper(Child(out=b'x'*100000,err=b'e'*20000,code=0))
        for name,cap in [('stdout',65536),('stderr',16384)]:
            self.assertEqual(sum(len(base64.b64decode(event['bytes']))for event in events if event.get('stream')==name),cap)
        self.assertTrue(events[-1]['outputTruncated'])
    def test_timeout_keeps_partial_data_and_actual_exit(self):
        child=Child(code=-9,timeout=True);_,events=self.run_wrapper(child)
        self.assertTrue(child.killed);self.assertTrue(events[-1]['timedOut']);self.assertEqual(events[-1]['status'],-9)
        self.assertTrue(any(event.get('heliosContainedChunk')for event in events))
    def test_frames_stay_on_the_execution_thread_and_below_protocol_limit(self):
        observed=[];caller=threading.get_ident()
        self.module['_helios_emit']=lambda value:observed.append((threading.get_ident(),value))
        self.run_wrapper(Child(out=b'x'*100000,err=b'e'*20000,code=0))
        self.assertTrue(observed)
        self.assertTrue(all(thread==caller for thread,_ in observed))
        self.assertTrue(all(len(json.dumps(value).encode('utf-8'))<16384 for _,value in observed))
    def test_wait_failure_keeps_partial_output_and_unknown_exit(self):
        child=Child()
        child.wait=lambda timeout:(_ for _ in ()).throw(OSError('fixture wait failure'))
        _,events=self.run_wrapper(child)
        self.assertIsNone(events[-1]['status'])
        self.assertIn('wait failed',events[-1]['error'])
        self.assertEqual(b''.join(base64.b64decode(event['bytes'])for event in events if event.get('stream')=='stdout'),b'partial\x00\xff')
    def test_powershell_and_python_probes_use_only_managed_paths(self):
        seen,_=self.run_wrapper(Child(code=0),{'kind':'PowerShell','command':'Write-Output fixture'})
        self.assertEqual(Path(seen[0][0][0][0]),Path('C:/managed/powershell/pwsh-headless.exe'))
        self.assertEqual(seen[0][0][0][1:6],['-NoLogo','-NoProfile','-NonInteractive','-Mta','-Command'])
        seen,_=self.run_wrapper(Child(code=0),{'kind':'Probe','program':'Python','args':['--version']})
        self.assertEqual(seen[0][0][0],['C:/managed/python.exe','-I','-B','--version'])
    def test_snapshot_hashes_actual_untracked_content_in_contained_body(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);(root/'file.txt').write_bytes(b'first');self.payload['request']['cwd']=str(root)
            self.payload['request']['command']={'kind':'GitSnapshot'}
            def capture():
                children=iter([Child(out=b'?? file.txt\0',err=b'',code=0),Child(out=b'',err=b'',code=0)])
                output=io.StringIO()
                with patch.object(subprocess,'Popen',side_effect=lambda *a,**k:next(children)),contextlib.redirect_stdout(output):self.module['_helios_contained_command'](self.payload)
                return json.loads(base64.b64decode(json.loads(output.getvalue().splitlines()[0])['bytes']))
            first=capture();(root/'file.txt').write_bytes(b'second');second=capture()
            self.assertEqual(first['status'],second['status']);self.assertNotEqual(first['untrackedHash'],second['untrackedHash'])

if __name__=='__main__':unittest.main()
