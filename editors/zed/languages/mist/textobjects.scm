(function_declaration
  body: (block "{" (_)* @function.inside "}")) @function.around

(struct_declaration
  body: (field_list "{" (_)* @class.inside "}")) @class.around

(enum_declaration
  body: (variant_list "{" (_)* @class.inside "}")) @class.around

(impl_block
  body: (method_list "{" (_)* @class.inside "}")) @class.around

(trait_declaration
  body: (trait_body "{" (_)* @class.inside "}")) @class.around

(function_signature) @function.around

(closure_expression body: (_) @function.inside) @function.around

(line_comment)+ @comment.around
(block_comment) @comment.around
