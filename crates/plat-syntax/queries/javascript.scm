; JavaScript only: classes have plain identifiers and no types.
(class_declaration name: (identifier) @name) @decl.class
(field_definition
  property: (_) @name
  value: [(arrow_function) (function_expression)]) @decl.function
(field_definition property: (_) @name) @decl.field

(class_heritage [
  (identifier) @ref.extends
  (member_expression property: (property_identifier) @ref.extends)])

(formal_parameters (identifier) @local)
