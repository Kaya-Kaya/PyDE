"""Shared variable inspector for paused debugger frames and notebook kernels."""

import inspect
import itertools
import json
import reprlib
import sys
import types


class Preview(reprlib.Repr):
    def __init__(self):
        super().__init__()
        self.maxstring = self.maxother = 240
        self.maxlevel = 3
        self.cache = {}

    def full_repr(self, obj):
        # Keep a reference until resume so Python can't reuse an id. Never
        # hash or compare the debugged object itself (it may be unhashable).
        key = id(obj)
        if key not in self.cache:
            try:
                result = repr(obj)
            except BaseException:
                try:
                    result = object.__repr__(obj)
                except BaseException:
                    result = '<unavailable>'
            self.cache[key] = (obj, result[:1000000])
        return self.cache[key][1]

    def repr_instance(self, obj, level):
        # reprlib also routes floats, booleans and None through this method,
        # including when they occur inside a container.
        result = self.full_repr(obj)
        if len(result) <= self.maxother:
            return result
        left = (self.maxother - 3) // 2
        return result[:left] + '...' + result[-(self.maxother - 3 - left):]

    def display(self, value):
        try:
            return self.repr(value)[:1024]
        except BaseException:
            return '<unavailable>'

HIDDEN = {'__pdb_convenience_variables', '__return__', '__exception__', '__builtins__'}
GROUPS = ('Non-public', 'Class attributes', 'Methods', 'Functions', 'Classes',
          'Modules', 'Special variables')
PAGE = 100


def category(name, value, *, member=False, inherited=False):
    if name.startswith('__') and name.endswith('__'):
        return 'Special variables'
    if name.startswith('_'):
        return 'Non-public'
    if isinstance(value, type):
        return 'Classes'
    if isinstance(value, types.ModuleType):
        return 'Modules'
    if inspect.isroutine(value) or isinstance(value, (classmethod, staticmethod)):
        return 'Methods' if member else 'Functions'
    if inherited:
        return 'Class attributes'
    return None


def members(value):
    """Read stored attributes and unbound class members, never call properties."""
    cls = value if isinstance(value, type) else type(value)
    seen = set()
    if not isinstance(value, type):
        try:
            fields = object.__getattribute__(value, '__dict__')
        except (AttributeError, TypeError):
            fields = {}
        for name, item in list(fields.items()):
            if isinstance(name, str):
                seen.add(name)
                yield name, item, False
    for base in cls.__mro__:
        for name, item in list(vars(base).items()):
            if name in seen or name in ('__dict__', '__weakref__'):
                continue
            seen.add(name)
            inherited = True
            if isinstance(item, types.MemberDescriptorType) and not isinstance(value, type):
                try:
                    item = item.__get__(value, cls)
                except AttributeError:
                    continue
                inherited = False
            yield name, item, inherited


def expandable(value):
    if isinstance(value, (list, tuple, set, frozenset, dict)):
        return bool(value)
    if isinstance(value, (types.ModuleType, type)):
        return True
    return not (inspect.isroutine(value) or isinstance(value, (property, classmethod, staticmethod))) and (
        type(value).__module__ != 'builtins' or type(value).__dictoffset__ != 0
    )


def enclosing_bindings(frame, entries):
    # Captured cells survive even after the outer function has returned.
    names = {name: value for name, value, _ in entries if name in frame.f_code.co_freevars}
    # Uncaptured names are available only while the defining function is on
    # the stack. Verify lexical nesting, rather than treating callers as scopes.
    child = frame.f_code
    outer = frame.f_back
    while outer is not None:
        code = outer.f_code
        if code.co_flags & inspect.CO_OPTIMIZED and any(c is child for c in code.co_consts):
            for name, value in list(outer.f_locals.items()):
                if isinstance(name, str) and name not in HIDDEN:
                    names.setdefault(name, value)
            child = code
        outer = outer.f_back
    return [(name, value, False) for name, value in names.items()]


def set_binding(frame, scope, name, expression):
    value = eval(expression, frame.f_globals, frame.f_locals)
    if scope == 'Globals':
        frame.f_globals[name] = value
        return
    # Python 3.13+ gives debuggers a write-through frame locals proxy.
    if sys.version_info < (3, 13) and frame.f_code.co_flags & inspect.CO_OPTIMIZED:
        if sys.implementation.name != 'cpython':
            raise RuntimeError('Local editing requires CPython or Python 3.13+')
        import ctypes
        sync = ctypes.pythonapi.PyFrame_LocalsToFast
        sync.argtypes = [ctypes.py_object, ctypes.c_int]
        sync.restype = None
        frame.f_locals[name] = value
        sync(frame, 0)
    else:
        frame.f_locals[name] = value


class Inspector:
    def __init__(self):
        self.expanded = {}
        self.limits = {}
        self.watches = []
        self.current = {}
        self.frame = None

    def begin(self, frame):
        self.previous, self.current = self.current, {}
        self.changed = set()
        self.preview = Preview()
        self.frame_results = {}
        self.select_frame(frame)

    def select_frame(self, frame):
        self.frame = frame
        self.results = self.frame_results.setdefault(id(frame), {})
        self.error = None
        self.clipboard = None
        self.edit_value = None

    def release(self):
        self.frame = None
        self.preview = None
        self.frame_results.clear()
        self.targets = []
        self.results = {}

    def group(self, path, label, count=None, default=False):
        opened = self.expanded.get(path, default)
        self.targets.append((path, ('toggle', opened)))
        self.rows.append(dict(name=label, depth=len(path)-1, group=True,
                              expanded=opened, count=count))
        return opened

    def variable(self, path, name, value, ancestors=(), binding=None, watch=False, error=None):
        recursive = id(value) in ancestors
        shown = error or ('circular reference' if recursive else self.preview.display(value))
        typename = 'Error' if error else type(value).__name__
        can_open = not error and not recursive and len(ancestors) < 16 and expandable(value)
        opened = self.expanded.get(path, path[0] in ('Locals', 'Enclosing') and name == 'self' and not ancestors) if can_open else None
        scope = self.frame.f_globals if path[0] == 'Globals' else self.frame
        key = (id(scope), path)
        preview = (typename, shown)
        # Decide once per pause. Edits update the next pause's baseline only.
        if key not in self.current and key in self.previous and self.previous[key] != preview:
            self.changed.add(key)
        self.current[key] = preview
        self.targets.append((path, ('value', opened, value, binding, error)))
        self.rows.append(dict(name=name, depth=len(path)-1, type_name=typename, value=shown,
                              expanded=opened, editable=binding is not None, watch=watch,
                              changed=key in self.changed, error=bool(error), recursive=recursive))
        if opened:
            try:
                self.children(path, value, ancestors + (id(value),))
            except Exception as exc:
                self.error = f'Cannot inspect {name}: {exc}'

    def children(self, path, value, ancestors):
        if isinstance(value, (list, tuple, set, frozenset, dict)):
            limit = self.limits.get(path, PAGE)
            entries = value.items() if isinstance(value, dict) else enumerate(value)
            for i, (key, item) in enumerate(itertools.islice(entries, limit)):
                name = '[' + self.preview.display(key) + ']'
                self.variable(path + ((i, name),), name, item, ancestors)
            if len(value) > limit:
                self.targets.append((path + ('more',), ('more', limit)))
                self.rows.append(dict(name=f'Show more ({len(value)-limit} left)', depth=len(path), group=True))
        elif isinstance(value, types.ModuleType):
            self.section(path, self.bindings(vars(value)), ancestors)
        else:
            self.section(path, members(value), ancestors)

    @staticmethod
    def bindings(mapping):
        return [(k, v, False) for k, v in list(mapping.items()) if isinstance(k, str) and k not in HIDDEN]

    def section(self, path, entries, ancestors=(), editable=False):
        groups = {label: [] for label in GROUPS}
        inline = []
        for name, value, inherited in entries:
            receiver = editable and path[0] in ('Locals', 'Enclosing') and name in ('self', 'cls')
            label = None if receiver else category(name, value, member=bool(ancestors), inherited=inherited)
            writable = editable and (path[0] != 'Enclosing' or name in self.frame.f_code.co_freevars)
            entry = (name, value, (path[0], name) if writable else None)
            if receiver:
                inline.insert(0, entry)
            elif label:
                groups[label].append(entry)
            else:
                inline.append(entry)
        for name, value, binding in inline:
            self.variable(path + (name,), name, value, ancestors, binding)
        for label, entries in groups.items():
            group = path + (label,)
            if entries and self.group(group, label, len(entries)):
                for name, value, binding in entries:
                    self.variable(group + (name,), name, value, ancestors, binding)

    def globals(self):
        return self.bindings(self.frame.f_globals)

    def snapshot(self):
        self.rows, self.targets = [], []
        frame = self.frame
        if self.watches and self.group(('Watches',), 'Watches', len(self.watches), True):
            # Finish any potentially mutating evaluations before rendering aliases.
            if any(expr not in self.results for expr in self.watches):
                self.preview.cache.clear()
            for expr in self.watches:
                if expr not in self.results:
                    try:
                        self.results[expr] = (eval(expr, frame.f_globals, frame.f_locals), None)
                    except BaseException as exc:
                        self.results[expr] = (None, f'{type(exc).__name__}: {exc}')
            for expr in self.watches:
                value, error = self.results[expr]
                self.variable(('Watches', expr), expr, value, watch=True, error=error)
        local = frame.f_locals
        if local is not frame.f_globals:
            free = set(frame.f_code.co_freevars)
            entries = self.bindings(local)
            for label, scope in [('Locals', [item for item in entries if item[0] not in free]),
                                 ('Enclosing', enclosing_bindings(frame, entries))]:
                if scope and self.group((label,), label, len(scope), True):
                    self.section((label,), scope, editable=True)
        globals_ = self.globals()
        if self.group(('Globals',), 'Globals', len(globals_), True):
            self.section(('Globals',), globals_, editable=True)
        return dict(rows=self.rows, error=self.error, clipboard=self.clipboard,
                    edit_value=self.edit_value)

    def inspect(self, request):
        self.error = self.clipboard = self.edit_value = None
        try:
            action = request['action']
            if action == 'watch':
                expr = request['expression']
                if expr not in self.watches:
                    self.watches.append(expr)
                self.expanded[('Watches',)] = True
                return
            path, target = self.targets[request['row']]
            if action == 'toggle':
                if target[0] == 'more':
                    self.limits[path[:-1]] = target[1] + PAGE
                elif target[1] is not None:
                    self.expanded[path] = not target[1]
            elif action == 'remove_watch':
                self.watches.remove(path[1])
                for results in self.frame_results.values():
                    results.pop(path[1], None)
            elif action == 'copy':
                self.clipboard = target[4] or self.preview.full_repr(target[2])
            elif action == 'begin_edit' and target[3] is not None:
                self.edit_value = self.preview.full_repr(target[2])
            elif action == 'edit':
                self.preview.cache.clear()
                for results in self.frame_results.values():
                    results.clear()
                set_binding(self.frame, *target[3], request['expression'])
        except BaseException as exc:
            self.error = f'{type(exc).__name__}: {exc}'
