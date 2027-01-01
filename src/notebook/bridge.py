"""JSON-lines adapter for a single local IPython kernel. Only the controller reads stdin."""
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time

from jupyter_client import KernelManager


def send(event, **data):
    print(json.dumps(dict(event=event, **data)), flush=True)


def read_commands(commands):
    try:
        for line in sys.stdin.buffer:
            commands.put(json.loads(line))
    finally:
        commands.put({'op': 'shutdown'})


# Use the selected interpreter, including its venv. The bridge may have been
# provisioned in a separate uv overlay built for this same Python version.
BOOT = '''
import sys, json, os
sys.path.extend(p for p in json.loads(sys.argv.pop(1)) if p not in sys.path)
from ipykernel.kernelapp import IPKernelApp
sys.path.insert(0, os.getcwd())
IPKernelApp.launch_instance()
'''


class PythonKernel(KernelManager):
    def format_kernel_cmd(self, extra_arguments=None):
        return [sys.argv[1], '-I', '-c', BOOT, json.dumps(sys.path),
                '-f', os.path.abspath(self.connection_file)]


# Keep inspection out of the execution history. Avoid calling arbitrary object
# repr methods when a user merely runs a cell.
VARIABLES = '''[
    (k, type(v).__name__, repr(v)[:240] if type(v) in (int, float, complex, bool, type(None))
     else repr(v[:240]) if type(v) in (str, bytes)
     else str(len(v)) + ' items' if type(v) in (list, dict, tuple, set, frozenset)
     else '')
    for k, v in list(get_ipython().user_ns.items())
    if not k.startswith('_') and k not in ('In','Out','get_ipython','exit','quit','open')
][:300]'''


def main():
    commands = queue.Queue()
    threading.Thread(target=read_commands, args=(commands,), daemon=True).start()
    with tempfile.TemporaryDirectory() as runtime:
        manager = PythonKernel(connection_file=os.path.join(runtime, 'kernel.json'), autorestart=False)
        client = None
        try:
            manager.start_kernel(cwd=sys.argv[2], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            client = manager.blocking_client()
            client.start_channels()
            client.wait_for_ready(timeout=30)
            send('ready', python=sys.argv[1], version=sys.version.split()[0])
            request = None
            checks = time.monotonic()
            completions = {}
            while True:
                if time.monotonic() - checks > 1:
                    if not manager.is_alive():
                        raise RuntimeError('Kernel stopped')
                    checks = time.monotonic()
                try:
                    command = commands.get(timeout=0.01 if request or completions else 0.15)
                except queue.Empty:
                    command = {}
                op = command.get('op')
                if op == 'shutdown':
                    return
                if op == 'interrupt':
                    manager.interrupt_kernel()
                elif op == 'input':
                    client.input(command['value'])
                elif op == 'complete':
                    mid = client.complete(command['source'], command['cursor'])
                    completions[mid] = command['id']
                elif op == 'run' and request is None:
                    request = client.execute(command['source'], allow_stdin=True,
                                             user_expressions={'vars': VARIABLES})
                    reply = None
                    idle = False
                    remaining = 16 * 1024 * 1024
                    truncated = False
                    clear_next = False
                for channel, get in [('stdin', client.get_stdin_msg), ('shell', client.get_shell_msg),
                                     ('iopub', client.get_iopub_msg)]:
                    for _ in range(64):
                        try:
                            msg = get(timeout=0)
                        except queue.Empty:
                            break
                        parent = msg['parent_header'].get('msg_id')
                        kind, content = msg['msg_type'], msg['content']
                        if kind == 'complete_reply' and parent in completions:
                            send('complete', id=completions.pop(parent), matches=content.get('matches', [])[:200],
                                 start=content.get('cursor_start', 0))
                        if request is None or parent != request:
                            continue
                        if kind == 'input_request':
                            send('input', prompt=content['prompt'], password=content['password'])
                        elif kind == 'execute_reply':
                            reply = content
                        elif kind == 'status' and content['execution_state'] == 'idle':
                            idle = True
                        elif kind == 'clear_output':
                            clear_next = content.get('wait', False)
                            if not clear_next:
                                send('clear')
                        elif kind in ('stream', 'display_data', 'execute_result', 'error', 'update_display_data'):
                            if clear_next:
                                send('clear')
                                clear_next = False
                            display_id = content.pop('transient', {}).get('display_id')
                            content['output_type'] = 'display_data' if kind == 'update_display_data' else kind
                            if kind == 'error':
                                content = {k: content[k] for k in ('output_type','ename','evalue','traceback')}
                            remaining -= len(json.dumps(content))
                            if remaining >= 0:
                                send('output', output=content, display_id=display_id, update=kind=='update_display_data')
                            elif not truncated:
                                truncated = True
                                send('output', output={'output_type':'stream','name':'stderr','text':'Output truncated\n'})
                if request and idle and reply is not None:
                    import ast
                    try:
                        variables = ast.literal_eval(reply['user_expressions']['vars']['data']['text/plain'])
                    except (KeyError, SyntaxError, ValueError):
                        variables = None
                    send('done', count=reply.get('execution_count'), ok=reply['status']=='ok', variables=variables)
                    request = None
        finally:
            if client:
                client.stop_channels()
            if manager.has_kernel:
                manager.shutdown_kernel(now=True)


try:
    main()
except Exception as error:
    send('failure', message=str(error) or type(error).__name__)
