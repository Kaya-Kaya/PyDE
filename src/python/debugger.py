"""Embedded pdb adapter. Frame zero is the innermost frame in the UI."""
import json
import linecache
import pdb
import sys
import traceback


class Debugger(pdb.Pdb):
    def __init__(self, commands, filename, breakpoints):
        super().__init__(stdin=commands, stdout=sys.stdout, readrc=False,
                         skip=('codecs', 'encodings.*'))
        self.filename = filename
        self.inspector = Inspector()
        self.first_line = True
        self.sync_breakpoints(breakpoints)

    def sync_breakpoints(self, lines):
        self.clear_all_breaks()
        for line in lines:
            self.set_break(self.filename, line)

    def message(self, msg):
        # Keep pdb banners out of program output.
        pass

    def user_line(self, frame):
        if self.first_line:
            self.first_line = False
            if not self.get_break(self.canonic(frame.f_code.co_filename), frame.f_lineno):
                self.set_continue()
                return
        super().user_line(frame)

    def user_exception(self, frame, exc_info):
        # A trace event cannot yet tell if the program will catch the error.
        pass

    def user_return(self, frame, return_value):
        # Skip the extra pdb stop on the last executed line.
        pass

    def cmdloop(self, intro=None):
        # bdb includes its own run() frame as the bottom of the stack.
        self.inspect_stack([(frame, line) for frame, line in reversed(self.stack)
                            if frame is not self.botframe])

    def inspect_stack(self, frames, exception=None):
        stack = []
        for frame, line in frames:
            path = frame.f_code.co_filename
            stack.append(dict(name=frame.f_code.co_name, file=path, line=line or 0,
                              script=path == self.filename,
                              source=linecache.getline(path, line).strip()[:500] if line else ''))
        # If a library raised the error, show the nearest call in the user's code.
        selected = next((i for i, f in enumerate(stack) if f['script']), 0) if exception else 0
        inspector = self.inspector
        inspector.begin(frames[selected][0])
        try:
            while True:
                current = stack[selected]
                payload = dict(line=current['line'] if current['script'] else None,
                               stack=dict(frames=stack, selected=selected, exception=exception),
                               variables=inspector.snapshot())
                self.stdout.write('\x1ePYDE_PAUSED:' + json.dumps(payload) + '\n')
                self.stdout.flush()
                message = self.stdin.readline()
                if not message:
                    if not exception:
                        self.set_quit()
                    return
                request = json.loads(message)
                if request['action'] == 'resume':
                    command = request['command'].strip()
                    if exception:
                        if command == 'continue':
                            return
                    elif command in ('next', 'step', 'continue'):
                        # Inspecting a caller must not change the target of Next.
                        self.sync_breakpoints(request['breakpoints'])
                        self.onecmd(command)
                        return
                elif request['action'] == 'select_frame':
                    index = request['index']
                    if 0 <= index < len(frames) and index != selected:
                        selected = index
                        inspector.select_frame(frames[selected][0])
                else:
                    inspector.inspect(request)
        finally:
            inspector.release()


def run_debugger(code, namespace, commands, breakpoints, active_file, watches):
    debugger = Debugger(commands, active_file, breakpoints)
    debugger.inspector.watches = watches
    try:
        debugger.run(code, namespace)
    except Exception as exc:
        # Traceback line numbers survive unwinding through finally blocks.
        tb = exc.__traceback__
        while tb and tb.tb_frame.f_code is not code:
            tb = tb.tb_next
        if tb is None:
            raise
        frames = list(traceback.walk_tb(tb))
        frames.reverse()
        try:
            message = str(exc)
        except Exception:
            message = '<message unavailable>'
        debugger.inspect_stack(frames, dict(kind=type(exc).__name__, message=message))
        traceback.print_exception(type(exc), exc, tb)
        raise SystemExit(1) from None
