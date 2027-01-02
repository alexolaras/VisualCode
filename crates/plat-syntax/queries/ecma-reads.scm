; Shared by JavaScript, TypeScript and TSX. Comes after all others, because it takes what they leave.

; Values that are read, and functions that are passed on.
(primary_expression/identifier) @ref.read
(shorthand_property_identifier) @ref.read
(member_expression property: [(property_identifier) (private_property_identifier)] @ref.read)
; `{ size: 1 }` sets the `size` of whatever type the object has to be.
(pair key: (property_identifier) @ref.write)
; `const { size } = options` reads `options.size`.
(object_pattern [
  (shorthand_property_identifier_pattern) @ref.read
  (object_assignment_pattern left: (shorthand_property_identifier_pattern) @ref.read)
  (pair_pattern key: (property_identifier) @ref.read)])

; What a module takes out of an object that way is no block. Whoever uses it uses the property.
(program [
  (lexical_declaration (variable_declarator name: (object_pattern [
    (shorthand_property_identifier_pattern) @ref.read @alias
    (object_assignment_pattern left: (shorthand_property_identifier_pattern) @ref.read @alias)
    (pair_pattern key: (property_identifier) @ref.read value: [
      (identifier) @alias
      (assignment_pattern left: (identifier) @alias)])])))
  (export_statement (lexical_declaration (variable_declarator name: (object_pattern [
    (shorthand_property_identifier_pattern) @ref.read @alias
    (object_assignment_pattern left: (shorthand_property_identifier_pattern) @ref.read @alias)
    (pair_pattern key: (property_identifier) @ref.read value: [
      (identifier) @alias
      (assignment_pattern left: (identifier) @alias)])]))))])

; ---------- names that mean something only inside a function ----------
(variable_declarator name: (identifier) @local)
(arrow_function parameter: (identifier) @local)
(catch_clause parameter: (identifier) @local)
(for_in_statement left: (identifier) @local)
(rest_pattern (identifier) @local)
(array_pattern (identifier) @local)
(assignment_pattern left: (identifier) @local)
(object_pattern [
  (shorthand_property_identifier_pattern) @local
  (object_assignment_pattern left: (shorthand_property_identifier_pattern) @local)
  (pair_pattern value: (identifier) @local)])
