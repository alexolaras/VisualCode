; TypeScript and TSX only.

; ---------- declarations ----------
(function_signature name: (identifier) @name) @decl.function
(class_declaration name: (type_identifier) @name) @decl.class
(abstract_class_declaration name: (type_identifier) @name) @decl.class
(interface_declaration name: (type_identifier) @name) @decl.interface
(type_alias_declaration name: (type_identifier) @name) @decl.alias
(enum_declaration name: (identifier) @name) @decl.enum
(enum_assignment name: (_) @name) @decl.field
(enum_body name: (_) @name @decl.field)
(internal_module name: (_) @name) @decl.module
(module name: (_) @name) @decl.module

(method_signature name: (_) @name) @decl.function
(abstract_method_signature name: (_) @name) @decl.function
(public_field_definition
  name: (_) @name
  value: [(arrow_function) (function_expression)]) @decl.function
(public_field_definition name: (_) @name) @decl.field
(interface_body (property_signature name: (_) @name) @decl.field)
(type_alias_declaration value: (object_type (property_signature name: (_) @name) @decl.field))

; ---------- references ----------
(type_parameter name: (type_identifier) @ignore)

(extends_clause value: [
  (identifier) @ref.extends
  (member_expression property: (property_identifier) @ref.extends)])
(extends_type_clause type: [
  (type_identifier) @ref.extends
  (nested_type_identifier name: (type_identifier) @ref.extends)
  (generic_type name: (type_identifier) @ref.extends)
  (generic_type name: (nested_type_identifier name: (type_identifier) @ref.extends))])
(implements_clause [
  (type_identifier) @ref.implements
  (nested_type_identifier name: (type_identifier) @ref.implements)
  (generic_type name: (type_identifier) @ref.implements)
  (generic_type name: (nested_type_identifier name: (type_identifier) @ref.implements))])

(type_identifier) @ref.type
; `typeof config`, `typeof config.port`
(type_query [
  (identifier) @ref.type
  (member_expression
    object: (identifier)? @ref.type
    property: (property_identifier) @ref.type)])
; The namespace or enum in `Shape.Square`
(nested_type_identifier module: (identifier) @ref.type)
; `Order["id"]`
(lookup_type (literal_type (string (string_fragment) @ref.type)))

(import_require_clause source: (string (string_fragment) @ref.import))

(required_parameter pattern: (identifier) @local)
(optional_parameter pattern: (identifier) @local)
