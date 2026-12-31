/// <reference types="tree-sitter-cli/dsl" />
// Mist's grammar, after docs/GRAMMAR.md. It accepts a
// little more than the compiler, which reports what is wrong: chained
// comparisons, and any expression as the target of an assignment.

// GRAMMAR.md §6.1, lowest to highest.
const PREC = {
  range: 1, or: 2, and: 3, not: 4, compare: 5, bitor: 6, bitxor: 7,
  bitand: 8, shift: 9, add: 10, multiply: 11, prefix: 12, power: 13, postfix: 14,
};

const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)), optional(','));
const commaSep = (rule) => optional(commaSep1(rule));

module.exports = grammar({
  name: 'mist',

  word: $ => $.identifier,
  extras: $ => [/[ \t\r\n]/, $.line_comment, $.block_comment],
  supertypes: $ => [$._expression, $._type, $._pattern],
  inline: $ => [$._block_like, $._value],

  conflicts: $ => [
    // `match state {` opens the arms and `if ready {` the block, `Position {` a
    // literal (§6.4): what follows the brace tells.
    [$._expression, $.struct_literal],
    [$.label, $._expression],
    // `break a {`, in a header.
    [$.label, $._expression, $.struct_literal],
    [$.label, $.struct_literal],
    [$.label, $.named_argument],
    [$._expression, $.loop_expression],
    // `draw(x)`: only the `as` tells.
    [$._expression, $.draw_expression],
  ],

  rules: {
    source_file: $ => repeat(choice($._declaration, $._statement, ';')),

    line_comment: _ => token(seq('//', /[^\n]*/)),
    block_comment: _ => token(seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/')),

    // Declarations (§3, §4).

    _declaration: $ => choice(
      $.function_declaration,
      $.struct_declaration,
      $.enum_declaration,
      $.const_declaration,
      $.type_declaration,
      $.trait_declaration,
      $.impl_block,
      $.link_declaration,
      $.expose_declaration,
      $.remote_declaration,
      $.processors_declaration,
      $.import_declaration,
    ),

    function_declaration: $ => seq(
      optional('export'), 'func',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', choice($._type, $.function_type)))),
      field('body', $.block),
    ),
    type_parameters: $ => seq('<', commaSep1($.type_parameter), '>'),
    type_parameter: $ => seq(
      optional('const'), field('name', $.identifier),
      optional(seq(':', field('bounds', $.trait_bounds))),
    ),
    // `T: Shape + Named` (D44).
    trait_bounds: $ => seq($._type_name, repeat(seq('+', $._type_name))),
    // `self` is only right first in an `impl` block (D24).
    parameters: $ => seq('(', commaSep(choice($.self_parameter, $.parameter)), ')'),
    self_parameter: $ => seq(optional(seq('&', optional('mut'))), $.self),
    self: _ => 'self',
    parameter: $ => seq(
      $._parameter_name, ':', field('type', choice($._type, $.function_type)),
      optional(seq('=', field('default', $._expression))),
    ),

    // A pattern takes apart what it is given (D33).
    _parameter_name: $ => choice(
      field('name', $.identifier), field('pattern', $._let_pattern),
    ),
    _let_pattern: $ => choice(
      $.wildcard, $.tuple_pattern, $.struct_pattern, $.variant_pattern, $.scoped_identifier,
    ),

    struct_declaration: $ => seq(
      optional('export'), 'struct',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('body', $.field_list),
    ),
    field_list: $ => seq('{', commaSep($.field), '}'),
    field: $ => seq(
      field('name', $.identifier), ':', field('type', $._type),
      optional(seq('=', field('default', $._expression))),
    ),

    enum_declaration: $ => seq(
      optional('export'), 'enum',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('body', $.variant_list),
    ),
    variant_list: $ => seq('{', commaSep($.variant), '}'),
    variant: $ => seq(
      field('name', $.identifier),
      optional(choice(
        seq('=', field('value', choice($.number, $.negative_number))),
        field('values', $.variant_values),
      )),
    ),
    variant_values: $ => seq('(', commaSep1($._type), ')'),

    const_declaration: $ => seq(
      optional('export'), 'const', field('name', $.identifier),
      optional(seq(':', field('type', $._type))),
      '=', field('value', $._expression), ';',
    ),

    // Another name for a type (D42).
    type_declaration: $ => seq(
      optional('export'), 'type', field('name', alias($.identifier, $.type_identifier)),
      optional(field('type_parameters', $.type_parameters)),
      '=', field('type', $._type), ';',
    ),

    // What a type must be able to do (D44).
    trait_declaration: $ => seq(
      optional('export'), 'trait', field('name', alias($.identifier, $.type_identifier)),
      field('body', $.trait_body),
    ),
    trait_body: $ => seq('{', repeat(choice(
      $.function_signature, alias($.method, $.function_declaration),
    )), '}'),
    function_signature: $ => seq(
      $._function_name,
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', choice($._type, $.function_type)))),
      ';',
    ),

    impl_block: $ => seq(
      'impl', optional(seq(field('trait', $._type_name), 'for')),
      field('type', $._type_name),
      optional(field('type_parameters', $.type_parameters)),
      field('body', $.method_list),
    ),
    // Constants go between the functions (D36).
    method_list: $ => seq(
      '{', repeat(choice(alias($.method, $.function_declaration), $.const_declaration)), '}',
    ),
    // `overload` is a word only here (D48).
    method: $ => seq(
      optional('overload'), $._function_name,
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', choice($._type, $.function_type)))),
      field('body', $.block),
    ),
    // `operator` is a word only before one that a type can have (D49).
    _function_name: $ => choice(
      seq('func', field('name', $.identifier)),
      seq('operator', field('name', $.operator_name)),
    ),
    operator_name: _ => choice('+', '-', '*', '/', '%', '**', 'compare'),

    link_declaration: $ => seq(
      'link', field('name', $.identifier),
      '=', field('block', $.identifier), ';',
    ),
    expose_declaration: $ => seq(
      'expose', field('name', $.identifier),
      ':', field('type', $._type), ';',
    ),
    remote_declaration: $ => seq(
      'remote', field('name', $.identifier),
      '=', field('block', $.identifier),
      field('body', $.field_list),
    ),
    processors_declaration: $ => seq(
      'processors', '{', commaSep($.processor), '}',
    ),
    processor: $ => seq(
      field('name', $.identifier), ':',
      field('value', choice($.identifier, $.number)),
    ),
    import_declaration: $ => seq(
      'import',
      repeat(seq('..', '/')),
      repeat(seq(field('folder', $.identifier), '/')),
      field('module', $.identifier),
      optional(seq('as', field('name', $.identifier))),
      ';',
    ),

    // Types (§4.3).

    _type: $ => choice(
      $._type_name,
      $.generic_type,
      $.reference_type,
      $.tuple_type,
      $.unit_type,
    ),
    _type_name: $ => choice(
      alias($.identifier, $.type_identifier),
      $.scoped_type_identifier,
    ),
    scoped_type_identifier: $ => seq(
      field('module', $.identifier), '::',
      field('name', alias($.identifier, $.type_identifier)),
    ),
    generic_type: $ => seq(
      field('name', $._type_name), field('arguments', $.type_arguments),
    ),
    type_arguments: $ => seq('<', commaSep1($._length), '>'),
    // `N * 2 + 1` (D27).
    _length: $ => choice($._type, $.number, $.length_expression, $.parenthesized_length),
    length_expression: $ => choice(
      prec.left(PREC.add, seq($._length, choice('+', '-'), $._length)),
      prec.left(PREC.multiply, seq($._length, choice('*', '/', '%'), $._length)),
    ),
    parenthesized_length: $ => seq('(', $._length, ')'),
    reference_type: $ => seq('&', optional('mut'), $._type),
    tuple_type: $ => seq('(', $._type, ',', commaSep1($._type), ')'),
    unit_type: _ => seq('(', ')'),
    // The type of a parameter, a `let` or a result only (D29).
    function_type: $ => prec.right(seq(
      'func', '(', commaSep($._type), ')',
      optional(seq('->', field('return_type', $._type))),
    )),

    // Statements (§5).

    _statement: $ => choice(
      $.let_statement,
      $.labeled_statement,
      $.assignment_statement,
      $.expression_statement,
    ),

    let_statement: $ => seq(
      'let',
      choice(
        seq(optional('mut'), field('name', $.identifier)),
        field('pattern', $._let_pattern),
      ),
      optional(seq(':', field('type', choice($._type, $.function_type)))),
      optional(seq(
        '=', field('value', $._value),
        optional(seq('else', field('alternative', $.block))),
      )),
      ';',
    ),

    // A label goes before a loop only (D22).
    labeled_statement: $ => seq(
      $.label, ':',
      choice(
        $.while_expression, $.for_expression, seq($.repeat_expression, ';'),
      ),
    ),
    label: $ => $.identifier,

    assignment_statement: $ => seq($._assignment, ';'),
    _assignment: $ => seq(
      field('left', $._expression),
      field('operator', choice(
        '=', '+=', '-=', '*=', '/=', '%=', '**=', '<<=', '>>=', '&=', '^=', '|=',
      )),
      field('right', $._value),
    ),
    // The body of an arm or a closure (D50).
    assignment: $ => prec.right($._assignment),

    // A block-like expression that starts a statement ends it (§2).
    expression_statement: $ => choice(
      seq($._value, ';'),
      prec(1, $._block_like),
    ),

    block: $ => seq(
      // A function may be declared in another (D41).
      '{', repeat(choice($._statement, $.function_declaration, ';')), optional($._value), '}',
    ),

    // Expressions (§6).

    _block_like: $ => choice(
      $.block,
      $.unsafe_block,
      $.if_expression,
      $.match_expression,
      $.while_expression,
      $.for_expression,
      $.loop_expression,
      $.ubind_expression,
      $.draw_expression,
    ),

    _expression: $ => choice(
      $.identifier,
      // `loop` is a name unless a block follows (D39).
      alias('loop', $.identifier),
      // So is `type` unless one follows (D42).
      alias('type', $.identifier),
      // `draw` too (D47), and the others that start a declaration (D44, D46).
      ...['draw', 'trait', 'link', 'expose', 'remote', 'processors'].map(word => alias(word, $.identifier)),
      $.scoped_identifier,
      $.generic_path,
      $.constant,
      $.number,
      $.string,
      $.format_string,
      $.boolean,
      $.null,
      $.unit,
      $.tuple_expression,
      $.array_literal,
      $.struct_literal,
      $.parenthesized_expression,
      $.unary_expression,
      $.binary_expression,
      $.range_expression,
      $.call_expression,
      $.field_expression,
      $.index_expression,
      $.repeat_expression,
      $.closure_expression,
      $._block_like,
    ),

    // `return` and the like stand where a whole expression does, but are no operand (D45).
    _value: $ => choice(
      $._expression, $.return_expression, $.break_expression, $.continue_expression,
    ),
    return_expression: $ => prec.right(seq('return', optional($._value))),
    // `break outer;` may be a label or a value: which one is up to the loops around (D39).
    break_expression: $ => prec.right(seq('break', optional(choice(
      prec.dynamic(1, $.label), $._value, seq($.label, $._value),
    )))),
    continue_expression: $ => prec.right(seq('continue', optional($.label))),

    binary_expression: $ => {
      const left = [
        [PREC.or, 'or'],
        [PREC.and, 'and'],
        [PREC.compare, choice('==', '!=', '<', '<=', '>', '>=')],
        [PREC.bitor, '|'],
        [PREC.bitxor, '^'],
        [PREC.bitand, '&'],
        [PREC.shift, choice('<<', '>>')],
        [PREC.add, choice('+', '-')],
        [PREC.multiply, choice('*', '/', '%')],
      ];
      const infix = (operator) => seq(
        field('left', $._expression),
        field('operator', operator),
        field('right', $._expression),
      );
      return choice(
        ...left.map(([level, operator]) => prec.left(level, infix(operator))),
        prec.right(PREC.power, infix('**')),
      );
    },
    range_expression: $ => prec.left(PREC.range, seq(
      field('start', $._expression), choice('..', '..='), field('end', $._expression),
    )),
    unary_expression: $ => choice(
      prec(PREC.not, seq('not', field('operand', $._expression))),
      prec(PREC.prefix, seq(
        choice('-', '~', '!', '*', seq('&', optional('mut'))),
        field('operand', $._expression),
      )),
    ),

    call_expression: $ => prec(PREC.postfix, seq(
      field('function', $._expression), field('arguments', $.arguments),
    )),
    arguments: $ => seq('(', commaSep(choice($._value, $.named_argument)), ')'),
    named_argument: $ => prec.dynamic(1, seq(
      field('name', $.identifier), ':', field('value', $._value),
    )),
    field_expression: $ => prec(PREC.postfix, seq(
      field('value', $._expression), '.',
      field('field', choice(alias($.identifier, $.field_identifier), $.tuple_index)),
    )),
    // `t.0.1` is two parts, not the number 0.1 (D26).
    tuple_index: _ => /0|[1-9][0-9]*/,
    index_expression: $ => prec(PREC.postfix, seq(
      field('value', $._expression), '[', field('index', choice($._expression, $.open_range)), ']',
    )),
    // `a[2..]` (D43).
    open_range: $ => choice(
      seq(choice('..', '..='), field('end', $._expression)),
      prec(PREC.range, seq(field('start', $._expression), '..')),
      '..',
    ),

    parenthesized_expression: $ => seq('(', $._value, ')'),
    // `_` is a part only of the places of an assignment (D38).
    tuple_expression: $ => seq('(', $._part, ',', commaSep1($._part), ')'),
    _part: $ => choice($._value, $.wildcard),
    array_literal: $ => seq('[', choice(
      commaSep1($._value),
      seq(field('value', $._expression), ';', field('length', $._expression)),
    ), ']'),
    // Where both fit, as in `if a { x } { y }`, the brace opens the block.
    struct_literal: $ => prec.dynamic(-1, seq(
      field('name', choice($.identifier, $.scoped_identifier)),
      '{', repeat(seq($.field_initializer, ',')),
      optional(choice($.field_initializer, seq('..', field('base', $._expression)))), '}',
    )),
    field_initializer: $ => seq(
      field('name', alias($.identifier, $.field_identifier)),
      optional(seq(':', field('value', $._value))),
    ),

    // Its body goes as far as an expression can (D29).
    closure_expression: $ => prec.right(seq(
      field('parameters', $.closure_parameters),
      choice(
        field('body', choice($._value, $.assignment)),
        seq('->', field('return_type', $._type), field('body', $.block)),
      ),
    )),
    closure_parameters: $ => seq('|', commaSep($.closure_parameter), '|'),
    closure_parameter: $ => seq(
      $._parameter_name, optional(seq(':', field('type', $._type))),
    ),

    unsafe_block: $ => seq('unsafe', $.block),
    // An `else` belongs to the `if` before it, not to the `let` around it.
    if_expression: $ => prec.right(seq(
      'if', field('condition', choice($._expression, $.let_condition)),
      field('consequence', $.block),
      optional(seq('else', field('alternative', choice($.block, $.if_expression)))),
    )),
    while_expression: $ => seq(
      'while', field('condition', choice($._expression, $.let_condition)), field('body', $.block),
    ),
    repeat_expression: $ => prec.right(seq(
      'repeat', field('body', $.block), 'until', field('condition', $._expression),
    )),
    for_expression: $ => seq(
      'for', optional(seq(field('index', choice($.identifier, $.wildcard)), ',')),
      $._parameter_name, 'in', field('iterable', $._expression),
      optional(seq('step', field('step', $._expression))),
      field('body', $.block),
    ),
    loop_expression: $ => seq(
      optional(seq($.label, ':')), 'loop', field('body', $.block),
    ),
    ubind_expression: $ => prec.right(seq(
      'ubind', field('unit', $._expression), 'as', field('name', $.identifier),
      optional('release'), field('body', $.block),
      optional(seq('else', field('alternative', $.block))),
    )),

    draw_expression: $ => seq(
      'draw', field('display', $._expression), 'as', field('name', $.identifier),
      field('body', $.block),
    ),

    match_expression: $ => seq(
      'match', field('value', $._expression), field('body', $.match_block),
    ),
    match_block: $ => seq(
      '{',
      optional(seq(repeat($.match_arm), alias($.last_match_arm, $.match_arm))),
      '}',
    ),
    match_arm: $ => seq(
      $._arm_head,
      field('value', choice(seq(choice($._value, $.assignment), ','), prec(1, $.block))),
    ),
    last_match_arm: $ => seq(
      $._arm_head,
      field('value', choice($._value, $.assignment)), optional(','),
    ),
    _arm_head: $ => seq(
      field('pattern', $._pattern), repeat(seq('|', field('pattern', $._pattern))),
      optional(seq('if', field('condition', $._expression))),
      '=>',
    ),
    _pattern: $ => choice(
      $.wildcard,
      $._pattern_value,
      $.range_pattern,
      $.mutable_pattern,
      $.tuple_pattern,
      $.variant_pattern,
      $.struct_pattern,
    ),
    // D33.
    mutable_pattern: $ => seq('mut', field('name', $.identifier)),
    tuple_pattern: $ => seq('(', commaSep1($._pattern), ')'),
    // A name alone is a short one, `Some` (D51).
    variant_pattern: $ => seq(
      field('variant', choice($.identifier, $.scoped_identifier)), '(', commaSep1($._pattern), ')',
    ),
    struct_pattern: $ => seq(
      field('type', choice($.identifier, $.scoped_identifier)),
      '{', repeat(seq($.field_pattern, ',')), optional(choice($.field_pattern, '..')), '}',
    ),
    field_pattern: $ => choice(
      seq(field('name', $.identifier), ':', field('pattern', $._pattern)),
      seq(optional('mut'), field('name', $.identifier)),
    ),
    // `let p = x`, after `if` and `while` (D34).
    let_condition: $ => seq(
      'let', field('pattern', $._pattern), repeat(seq('|', field('pattern', $._pattern))),
      '=', field('value', $._expression),
    ),
    // A name is that of a constant, or a new one.
    _pattern_value: $ => choice(
      $.identifier,
      $.scoped_identifier,
      $.constant,
      $.number,
      $.negative_number,
      $.string,
      $.boolean,
      $.null,
    ),
    range_pattern: $ => choice(
      seq(field('start', $._pattern_value), '..', optional(field('end', $._pattern_value))),
      seq(field('start', $._pattern_value), '..=', field('end', $._pattern_value)),
      seq(choice('..', '..='), field('end', $._pattern_value)),
    ),
    wildcard: _ => '_',
    negative_number: $ => seq('-', $.number),

    // Tokens (§1).

    // `State::Idle`, `shapes::area`, `shapes::Kind::Dot`, `Stack::<number, 8>::new`.
    scoped_identifier: $ => seq(
      field('path', choice($.identifier, $.scoped_identifier, $.generic_path)),
      '::', field('name', $.identifier),
    ),
    // `largest::<number>` (D27).
    generic_path: $ => seq(
      field('path', choice($.identifier, $.scoped_identifier)),
      '::', field('arguments', $.type_arguments),
    ),
    identifier: _ => /[A-Za-z_][A-Za-z0-9_]*/,
    constant: _ => /@[A-Za-z0-9][A-Za-z0-9-]*/,
    number: _ => token(choice(
      /0x[0-9a-fA-F][0-9a-fA-F_]*/,
      /0b[01][01_]*/,
      /[0-9][0-9_]*(\.[0-9][0-9_]*)?([eE][+-]?[0-9][0-9_]*)?/,
    )),
    string: $ => seq(
      '"',
      repeat(choice($.escape_sequence, $.string_content)),
      token.immediate('"'),
    ),
    string_content: _ => token.immediate(prec(1, /[^"\\\r\n]+/)),
    escape_sequence: _ => token.immediate(/\\[n"\\]/),
    // `f"{n} items"` (D35).
    format_string: $ => seq(
      'f"',
      repeat(choice(
        $.escape_sequence,
        alias($.brace_escape, $.escape_sequence),
        alias($.format_content, $.string_content),
        $.interpolation,
      )),
      token.immediate('"'),
    ),
    format_content: _ => token.immediate(prec(1, /[^"\\{}\r\n]+/)),
    brace_escape: _ => token.immediate(/\{\{|\}\}/),
    interpolation: $ => seq(token.immediate('{'), field('value', $._expression), '}'),
    boolean: _ => choice('true', 'false'),
    null: _ => 'null',
    unit: _ => seq('(', ')'),
  },
});
