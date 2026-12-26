(line_comment) @annotation

(function_declaration
  "export"? @context
  "inline"? @context
  "func" @context
  name: (identifier) @name) @item

(struct_declaration
  "export"? @context
  "struct" @context
  name: (identifier) @name) @item

(field name: (identifier) @name) @item

(enum_declaration
  "export"? @context
  "enum" @context
  name: (identifier) @name) @item

(variant name: (identifier) @name) @item

(impl_block "impl" @context type: (type_identifier) @name) @item

(const_declaration
  "export"? @context
  "const" @context
  name: (identifier) @name) @item

(link_declaration "link" @context name: (identifier) @name) @item
(expose_declaration "expose" @context name: (identifier) @name) @item
(remote_declaration "remote" @context name: (identifier) @name) @item

(source_file
  (let_statement
    "let" @context
    "mut"? @context
    name: (identifier) @name) @item)

(source_file
  (let_statement
    "let" @context
    pattern: (tuple_pattern) @name) @item)
