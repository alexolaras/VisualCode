; How to read these files
;
; @decl.KIND  a declaration, with its name in @name
; @ref.KIND   the exact token whose definition the language server should look up
; @ignore     a token that is never a reference
; @alias      a new name for the reference in the same pattern
; @local      a new name that only the code around it knows. What it stands for is no block
;
; When several patterns capture the same node, the one written first wins.

; ---------- declarations ----------
(function_item name: (identifier) @name) @decl.function
(function_signature_item name: (identifier) @name) @decl.function
(struct_item name: (type_identifier) @name) @decl.struct
(enum_item name: (type_identifier) @name) @decl.enum
(union_item name: (type_identifier) @name) @decl.union
(trait_item name: (type_identifier) @name) @decl.trait
(type_item name: (type_identifier) @name) @decl.alias
(associated_type name: (type_identifier) @name) @decl.alias
(field_declaration name: (field_identifier) @name) @decl.field
(enum_variant name: (identifier) @name) @decl.field
(const_item name: (identifier) @name) @decl.value
(static_item name: (identifier) @name) @decl.value
(macro_definition name: (identifier) @name) @decl.macro
; `mod name;` has no body here: its declarations live in another file.
(mod_item name: (identifier) @name body: (_)) @decl.module

; Members of an impl block belong to the type, not to the place where the block is.
(impl_item trait: (_)? @impl.trait type: (_) @impl.type) @scope.impl

; ---------- references ----------
(type_parameter name: (type_identifier) @ignore)
((type_identifier) @ignore (#eq? @ignore "Self"))

(call_expression function: [
  (identifier) @ref.call
  (scoped_identifier name: (identifier) @ref.call)
  (field_expression field: (field_identifier) @ref.call)
  (generic_function function: [
    (identifier) @ref.call
    (scoped_identifier name: (identifier) @ref.call)
    (field_expression field: (field_identifier) @ref.call)])])

(struct_expression name: [
  (type_identifier) @ref.instantiate
  (scoped_type_identifier name: (type_identifier) @ref.instantiate)
  (generic_type_with_turbofish type: (type_identifier) @ref.instantiate)
  (generic_type_with_turbofish type: (scoped_identifier name: (identifier) @ref.instantiate))])

(macro_invocation macro: [
  (identifier) @ref.macro
  (scoped_identifier name: (identifier) @ref.macro)])

; Macro arguments are loose tokens. The extractor looks for calls among them.
(macro_invocation (token_tree) @macro.tokens)

(assignment_expression left: (field_expression field: (field_identifier) @ref.write))
(compound_assignment_expr left: (field_expression field: (field_identifier) @ref.write))

(impl_item trait: [
  (type_identifier) @ref.implements
  (scoped_type_identifier name: (type_identifier) @ref.implements)
  (generic_type type: (type_identifier) @ref.implements)
  (generic_type type: (scoped_type_identifier name: (type_identifier) @ref.implements))])

(trait_item bounds: (trait_bounds [
  (type_identifier) @ref.extends
  (scoped_type_identifier name: (type_identifier) @ref.extends)
  (generic_type type: (type_identifier) @ref.extends)]))

; Every leaf of a use tree. An alias is a new local name, so only the path counts.
(use_declaration argument: [
  (identifier) @ref.import
  (scoped_identifier name: (identifier) @ref.import)])
(use_list [
  (identifier) @ref.import
  (self) @ref.import
  (scoped_identifier name: (identifier) @ref.import)])
(use_as_clause path: [
  (identifier) @ref.import
  (scoped_identifier name: (identifier) @ref.import)])
(use_wildcard [
  (identifier) @ref.import
  (super) @ref.import
  (crate) @ref.import
  (scoped_identifier name: (identifier) @ref.import)])

(type_identifier) @ref.type
