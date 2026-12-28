; GPUI keeps the first capture for a given span. Prefer explicit syntax over
; naming conventions, and leave symbolic operators in the normal foreground.
(class_definition name: (identifier) @type)
(function_definition name: (identifier) @function)
(class_definition superclasses: (argument_list (identifier) @type))

(decorator "@" @attribute)
(decorator (identifier) @attribute)
(decorator (attribute attribute: (identifier) @attribute))
(decorator (call function: (identifier) @attribute))
(decorator (call function: (attribute attribute: (identifier) @attribute)))

(parameters (identifier) @variable.special)
(lambda_parameters (identifier) @variable.special)
(typed_parameter (identifier) @variable.special)
(default_parameter name: (identifier) @variable.special)
(typed_default_parameter name: (identifier) @variable.special)
(parameters [(list_splat_pattern (identifier) @variable.special) (dictionary_splat_pattern (identifier) @variable.special)])
(lambda_parameters [(list_splat_pattern (identifier) @variable.special) (dictionary_splat_pattern (identifier) @variable.special)])
(typed_parameter [(list_splat_pattern (identifier) @variable.special) (dictionary_splat_pattern (identifier) @variable.special)])

; Generic names and their arguments have different parents in Python's tree.
(type (identifier) @type)
(generic_type (identifier) @type)
(member_type (identifier) @type)
(splat_type (identifier) @type)
(type (attribute attribute: (identifier) @type))
(type (subscript value: (attribute attribute: (identifier) @type)))

; Calls to built-in types and conventional class names are constructors.
((call function: (identifier) @type)
 (#any-of? @type "bool" "bytearray" "bytes" "complex" "dict" "enumerate" "filter"
  "float" "frozenset" "int" "list" "map" "memoryview" "object" "range" "reversed"
  "set" "slice" "str" "tuple" "type" "zip"))
((call function: (identifier) @type) (#match? @type "^_*[A-Z]"))
((call function: (attribute attribute: (identifier) @type)) (#match? @type "^_*[A-Z]"))
(call function: (identifier) @function)
(call function: (attribute attribute: (identifier) @function))

((attribute attribute: (identifier) @constant) (#match? @constant "^_*[A-Z][A-Z0-9_]*$"))
((attribute attribute: (identifier) @type) (#match? @type "^_*[A-Z]"))
(attribute attribute: (identifier) @property)
((identifier) @type
 (#any-of? @type "bool" "bytearray" "bytes" "complex" "dict" "enumerate" "filter"
  "float" "frozenset" "int" "list" "map" "memoryview" "object" "range" "reversed"
  "set" "slice" "str" "tuple" "type" "zip"))
((identifier) @constant (#match? @constant "^_*[A-Z][A-Z0-9_]*$"))
((identifier) @type (#match? @type "^_*[A-Z]"))
(identifier) @variable

[(true) (false) (none)] @boolean
[(integer) (float)] @number
(comment) @comment
[(string_start) (string_content) (string_end)] @string
(escape_sequence) @string.escape
(interpolation ["{" "}"] @punctuation.special)

[
 "and" "as" "assert" "async" "await" "break" "case" "class" "continue" "def"
 "del" "elif" "else" "except" "finally" "for" "from" "global" "if" "import"
 "in" "is" "is not" "lambda" "match" "nonlocal" "not" "not in" "or" "pass"
 "raise" "return" "try" "while" "with" "yield"
] @keyword
(type_alias_statement "type" @keyword)
