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
with open(sys.argv.pop(1), encoding='utf-8') as source:
    namespace = {}
    exec(source.read(), namespace)
    sys._pyde_inspect = namespace['NotebookInspector']().request
sys.path.insert(0, os.getcwd())
IPKernelApp.launch_instance()
'''


class PythonKernel(KernelManager):
    def format_kernel_cmd(self, extra_arguments=None):
        return [sys.argv[1], '-I', '-c', BOOT, json.dumps(sys.path),
                os.path.join(os.path.dirname(self.connection_file), 'inspector.py'),
                '-f', os.path.abspath(self.connection_file)]


def inspect_variables(client, command=None):
    # A silent request works even after a failed cell and never increments In[n].
    expression = f"__import__('sys')._pyde_inspect(get_ipython(), {command!r})"
    return client.execute('', silent=True, store_history=False, allow_stdin=False,
                          user_expressions={'vars': expression})


def main():
    inspector = json.loads(sys.stdin.buffer.readline())
    commands = queue.Queue()
    threading.Thread(target=read_commands, args=(commands,), daemon=True).start()
    with tempfile.TemporaryDirectory() as runtime:
        with open(os.path.join(runtime, 'inspector.py'), 'w', encoding='utf-8') as source:
            source.write(inspector)
        manager = PythonKernel(connection_file=os.path.join(runtime, 'kernel.json'), autorestart=False)
        client = None
        try:
            manager.start_kernel(cwd=sys.argv[2], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            client = manager.blocking_client()
            client.start_channels()
            client.wait_for_ready(timeout=30)
            send('ready', python=sys.argv[1], version=sys.version.split()[0])
            request = None
            inspection = None
            completed = None
            checks = time.monotonic()
            completions = {}
            while True:
                if time.monotonic() - checks > 1:
                    if not manager.is_alive():
                        raise RuntimeError('Kernel stopped')
                    checks = time.monotonic()
                try:
                    command = commands.get(timeout=0.01 if request or inspection or completions else 0.15)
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
                elif op == 'inspect':
                    inspection = inspect_variables(client, command['command'])
                elif op == 'run' and request is None:
                    request = client.execute(command['source'], allow_stdin=True)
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
                        if kind == 'execute_reply' and inspection and parent == inspection:
                            result = content.get('user_expressions', {}).get('vars', {})
                            variables = result.get('data', {}).get('application/json')
                            if variables is None:
                                variables = {'rows': [], 'error': result.get('evalue', 'Inspection failed')}
                            if completed is None:
                                send('variables', variables=variables)
                            else:
                                send('done', variables=variables, **completed)
                            completed = inspection = None
                            continue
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
                    completed = dict(count=reply.get('execution_count'), ok=reply['status']=='ok')
                    inspection = inspect_variables(client)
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
