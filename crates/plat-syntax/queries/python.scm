; See rust.scm for how to read this.

; ---------- declarations ----------
(function_definition name: (identifier) @name) @decl.function
(class_definition name: (identifier) @name) @decl.class
(type_alias_statement left: (type (identifier) @name)) @decl.alias
(module (expression_statement (assignment left: (identifier) @name) @decl.value))
(class_definition body: (block (expression_statement (assignment left: (identifier) @name) @decl.field)))

; ---------- references ----------
(decorator [
  (identifier) @ref.decorate
  (attribute attribute: (identifier) @ref.decorate)
  (call function: (identifier) @ref.decorate)
  (call function: (attribute attribute: (identifier) @ref.decorate))])
; A call to a class is a call here. The engine relabels it once the target is known.
(call function: [
  (identifier) @ref.call
  (attribute attribute: (identifier) @ref.call)])
(class_definition superclasses: (argument_list [
  (identifier) @ref.extends
  (attribute attribute: (identifier) @ref.extends)]))
(assignment left: (attribute attribute: (identifier) @ref.write))
(augmented_assignment left: (attribute attribute: (identifier) @ref.write))

; In `import a.b.c` and `from a.b import c`, the last name is the thing imported.
(import_statement name: (dotted_name (identifier) @ref.import .))
(import_statement name: (aliased_import name: (dotted_name (identifier) @ref.import .)))
(import_from_statement name: (dotted_name (identifier) @ref.import .))
(import_from_statement name: (aliased_import name: (dotted_name (identifier) @ref.import .)))

(type (identifier) @ref.type)
(type (attribute attribute: (identifier) @ref.type))
(type (generic_type (identifier) @ref.type))
