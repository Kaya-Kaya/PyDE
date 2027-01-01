"""Loaded alongside the debugger's inspector in a private kernel namespace."""


class NotebookInspector(Inspector):
    def group(self, path, label, count=None, default=False):
        if path == ('Globals',):
            if not self.watches:
                return True
            label = 'Namespace'
        return super().group(path, label, count, default)

    def snapshot(self):
        snapshot = super().snapshot()
        if not self.watches:
            # Keep the internal Globals path for edits and expansion state.
            for row in snapshot['rows']:
                row['depth'] -= 1
        return snapshot

    def globals(self):
        # IPython stores input/output history and helpers in the user namespace.
        hidden = self.shell.user_ns_hidden
        return [(name, value, inherited)
                for name, value, inherited in super().globals()
                if name not in hidden and not name.startswith('_')
                and name not in ('In', 'Out', 'get_ipython', 'exit', 'quit', 'open')][:300]

    def request(self, shell, command=None):
        if command is None:
            self.shell = shell
            namespace = shell.user_ns
            self.begin(types.SimpleNamespace(f_globals=namespace, f_locals=namespace))
        else:
            self.inspect(command)
        return Snapshot(self.snapshot())


class Snapshot:
    # A JSON representation avoids IPython's text truncation and repr parsing.
    def __init__(self, data):
        self.data = data

    def _repr_json_(self):
        return self.data
