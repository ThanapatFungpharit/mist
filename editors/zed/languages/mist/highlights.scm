; Zed gives a node the last pattern that matches it: general first.

(identifier) @variable
[(field_identifier) (tuple_index)] @property
(self) @variable.special
((identifier) @variable.special (#eq? @variable.special "self"))

[(line_comment) (block_comment)] @comment

; Literals and names

(number) @number
(negative_number) @number
(boolean) @boolean
(null) @constant.builtin
(string) @string
(format_string) @string
(interpolation ["{" "}"] @punctuation.special)
(escape_sequence) @string.escape
(constant) @constant
(wildcard) @variable.special

((constant) @variable.special
  (#any-of? @variable.special
    "@this" "@thisx" "@thisy" "@unit" "@links" "@ipt"
    "@time" "@tick" "@second" "@minute" "@waveNumber" "@waveTime"
    "@mapw" "@maph" "@blockCount" "@unitCount" "@itemCount" "@liquidCount"))

; Types

(type_identifier) @type
((type_identifier) @type.builtin
  (#any-of? @type.builtin
    "number" "bool" "str" "Array" "Vec" "Map" "Option" "Result" "Item" "Liquid" "Unit" "UnitType"
    "Block" "Building" "Team" "StatusEffect" "Weather" "Sound" "Canvas" "Marker"))

(struct_declaration name: (identifier) @type)
(enum_declaration name: (identifier) @type)
(type_parameter name: (identifier) @type)
(struct_literal name: (identifier) @type)
(struct_literal name: (scoped_identifier name: (identifier) @type))
(variant name: (identifier) @variant)
(trait_declaration name: (type_identifier) @type.interface)
(trait_bounds (type_identifier) @type.interface)
(impl_block trait: (type_identifier) @type.interface)
(struct_pattern type: (identifier) @type)

; Paths: a module's name is in lower case, a type's isn't

(import_declaration (identifier) @namespace)
(scoped_type_identifier module: (identifier) @namespace)
(scoped_identifier path: (identifier) @namespace)
((scoped_identifier path: (identifier) @type) (#match? @type "^[A-Z]"))
(scoped_identifier path: (scoped_identifier name: (identifier) @type))
(generic_path path: (identifier) @type)
((scoped_identifier path: (identifier) @_type name: (identifier) @variant)
  (#match? @_type "^[A-Z]"))
(scoped_identifier path: (scoped_identifier) name: (identifier) @variant)

; Constants of the program

(const_declaration name: (identifier) @constant)
((identifier) @constant (#match? @constant "^[A-Z][A-Z0-9_]+$"))
(field name: (identifier) @property)
(field_pattern name: (identifier) @property)

; Functions

(function_declaration name: (identifier) @function)
(function_signature name: (identifier) @function)
(operator_name "compare" @function)
(parameter name: (identifier) @variable.parameter)
(closure_parameter name: (identifier) @variable.parameter)
(named_argument name: (identifier) @variable.parameter)
(call_expression function: (identifier) @function)
(call_expression function: (scoped_identifier name: (identifier) @function))
(call_expression function: (generic_path path: (identifier) @function))
(call_expression function: (generic_path path: (scoped_identifier name: (identifier) @function)))
(call_expression function: (field_expression field: (field_identifier) @function.method))

; Short names of variants (D51)

((identifier) @variant (#any-of? @variant "Some" "None" "Ok" "Err"))

; Linked blocks, processors and their kinds

(link_declaration block: (identifier) @constant)
(remote_declaration block: (identifier) @constant)
(processor name: (identifier) @constant)
(processor value: (identifier) @type)

; Labels

(label (identifier) @label)

; Keywords

[
  "as" "break" "const" "continue" "else" "enum" "export" "for"
  "func" "if" "impl" "import" "in" "let" "match" "mut"
  "release" "repeat" "return" "step" "struct" "ubind" "unsafe"
  "until" "while"
] @keyword

; Names anywhere else
(loop_expression "loop" @keyword)
(type_declaration "type" @keyword)
(trait_declaration "trait" @keyword)
(link_declaration "link" @keyword)
(expose_declaration "expose" @keyword)
(remote_declaration "remote" @keyword)
(processors_declaration "processors" @keyword)
(function_declaration "overload" @keyword)
(function_declaration "operator" @keyword)
(function_signature "operator" @keyword)
(draw_expression "draw" @keyword)

["and" "or" "not"] @keyword.operator

; Operators and punctuation

[
  "+" "-" "*" "/" "%" "**" "==" "!=" "<" "<=" ">" ">=" "&" "|" "^" "~" "!"
  "<<" ">>" "=" "+=" "-=" "*=" "/=" "%=" "**=" "<<=" ">>=" "&=" "^=" "|="
  "->" "=>" ".." "..="
] @operator

["(" ")" "{" "}" "[" "]"] @punctuation.bracket
["." "," ":" "::" ";"] @punctuation.delimiter
[(type_arguments ["<" ">"] @punctuation.bracket) (type_parameters ["<" ">"] @punctuation.bracket)]
(closure_parameters "|" @punctuation.bracket)
