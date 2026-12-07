

# TODO

## 0. Fix & Foundation
- [ ] Replace runtime-invalid `NewType` checks with runtime-distinguishable operand types or a serializer that does not rely on `isinstance()`.
- [ ] Define dedicated operand types (e.g. `Address`, `Value`) and instruction-specific constraints.
- [ ] Model memory operands correctly, including numeric indices, quoted processor-variable keys, and the special `"strings"` source.
- [ ] Quote and escape string literals during MLOG serialization.
- [ ] Audit instruction serializers and route every operand through the appropriate serializer.
- [ ] Include supported content types (`Item`, `Liquid`, `Unit`, `Team`, etc.) in the operand model where appropriate.
- [ ] Remove `keyword` from `Op.__slots__`; it is a class-level `ClassVar`.
- [ ] Complete package exports in `__init__.py` files.
- [ ] Add tests for instruction serialization and invalid operands.

## 1. Instruction Coverage
- [ ] Implement Lookup instructions.
- [ ] Implement Block Control instructions.
- [ ] Implement Unit Control instructions.

## 2. Language Design
- [ ] Design and define language syntax.
- [ ] Define language keywords, operators, and data types.

## 3. Compiler Frontend
- [ ] Implement lexer/tokenizer.
- [ ] Implement parser.
- [ ] Define Abstract Syntax Tree (AST).

## 4. Semantic Analysis
- [ ] Implement symbol table and scope management.
- [ ] Implement name resolution.
- [ ] Implement type checking and operand validation.

## 5. Optimization
- [ ] Implement compiler optimization passes.
- [ ] Add constant folding and propagation.
- [ ] Add dead code elimination.
- [ ] Add jump optimization.

## 6. Code Generation
- [ ] Implement AST-to-MLOG code generation.
- [ ] Implement temporary variable allocation.
- [ ] Implement label generation and resolution.
- [ ] Generate and serialize MLOG output.

## 7. Testing
- [ ] Add lexer and parser tests.
- [ ] Add semantic analysis tests.
- [ ] Add code generation tests.
- [ ] Validate generated MLOG programs.
