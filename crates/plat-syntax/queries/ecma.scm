; Shared by JavaScript, TypeScript and TSX. See rust.scm for how to read this.

; ---------- declarations ----------
(function_declaration name: (identifier) @name) @decl.function
(generator_function_declaration name: (identifier) @name) @decl.function
(method_definition name: (_) @name) @decl.function

; Module-level variables. Those holding a function are functions.
(program (lexical_declaration (variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @decl.function))
(program (export_statement (lexical_declaration (variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @decl.function)))
(program (lexical_declaration (variable_declarator name: (identifier) @name) @decl.value))
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name) @decl.value)))
(program (variable_declaration (variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @decl.function))
(program (variable_declaration (variable_declarator name: (identifier) @name) @decl.value))

; An anonymous default export is called `default`, as importers see it.
(export_statement "default" @name value: [(arrow_function) (function_expression)] @decl.function)
(export_statement "default" @name value: (class) @decl.class)

; Functions stored in an object, as in `register({ perform: () => ... })`.
; Kept only outside function bodies; inside, they are implementation details.
(pair
  key: [(property_identifier) (string)] @name
  value: [(arrow_function) (function_expression)]) @decl.member

; ---------- references ----------
(decorator [
  (identifier) @ref.decorate
  (member_expression property: (property_identifier) @ref.decorate)
  (call_expression function: (identifier) @ref.decorate)
  (call_expression function: (member_expression property: (property_identifier) @ref.decorate))])
(call_expression function: [
  (identifier) @ref.call
  (member_expression property: [(property_identifier) (private_property_identifier)] @ref.call)])
(new_expression constructor: [
  (identifier) @ref.instantiate
  (member_expression property: (property_identifier) @ref.instantiate)])
(assignment_expression left: (member_expression property: [(property_identifier) (private_property_identifier)] @ref.write))
(augmented_assignment_expression left: (member_expression property: [(property_identifier) (private_property_identifier)] @ref.write))
(update_expression argument: (member_expression property: [(property_identifier) (private_property_identifier)] @ref.write))

(import_clause (identifier) @ref.import)
(namespace_import (identifier) @ref.import)
(import_specifier name: (identifier) @ref.import)
(export_specifier name: (identifier) @ref.import)

; These imports name nothing in particular, and refer to the file as a whole.
(import_statement . source: (string (string_fragment) @ref.import))
(export_statement "*" source: (string (string_fragment) @ref.import))
(export_statement (namespace_export) source: (string (string_fragment) @ref.import))
(call_expression function: (import) arguments: (arguments . (string (string_fragment) @ref.import)))
((call_expression
  function: (identifier) @ref.call
  arguments: (arguments . (string (string_fragment) @ref.import)))
  (#eq? @ref.call "require"))
