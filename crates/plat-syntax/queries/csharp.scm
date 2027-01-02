; See rust.scm for how to read this.

; ---------- declarations ----------
(namespace_declaration name: (_) @name) @decl.module
(file_scoped_namespace_declaration name: (_) @name) @decl.module

(class_declaration name: (identifier) @name) @decl.class
(struct_declaration name: (identifier) @name) @decl.struct
(record_declaration "struct" name: (identifier) @name) @decl.struct
(record_declaration name: (identifier) @name) @decl.class
(interface_declaration name: (identifier) @name) @decl.interface
(enum_declaration name: (identifier) @name) @decl.enum
(union_declaration name: (identifier) @name) @decl.union
; A delegate is a name for a function type.
(delegate_declaration name: (identifier) @name) @decl.alias

(method_declaration name: (identifier) @name) @decl.function
(constructor_declaration name: (identifier) @name) @decl.function
(local_function_statement name: (identifier) @name) @decl.function
; These have no name of their own, so a keyword or symbol stands in for it.
(destructor_declaration "~" @name) @decl.function
(indexer_declaration "this" @name) @decl.function
(operator_declaration operator: _ @name) @decl.function
(conversion_operator_declaration ["implicit" "explicit"] @name) @decl.function

(property_declaration name: (identifier) @name) @decl.field
(event_declaration name: (identifier) @name) @decl.field
(enum_member_declaration name: (identifier) @name) @decl.field
(field_declaration (variable_declaration (variable_declarator name: (identifier) @name) @decl.field))
(event_field_declaration (variable_declaration (variable_declarator name: (identifier) @name) @decl.field))
; The parameters of a record are its properties.
(record_declaration (parameter_list (parameter name: (identifier) @name) @decl.field))

; ---------- references ----------
; An operator applied to our own types is a call too, but it looks like any other sum or
; comparison. Those are not captured.
(invocation_expression function: (identifier) @ignore (#eq? @ignore "nameof"))
(assignment_expression left: (identifier) @ignore (#eq? @ignore "_"))

(attribute name: [
  (identifier) @ref.decorate
  (generic_name (identifier) @ref.decorate)
  (qualified_name name: (identifier) @ref.decorate)])

(invocation_expression function: [
  (identifier) @ref.call
  (generic_name (identifier) @ref.call)
  (member_access_expression name: (identifier) @ref.call)
  (member_access_expression name: (generic_name (identifier) @ref.call))
  (member_binding_expression name: (identifier) @ref.call)
  (member_binding_expression name: (generic_name (identifier) @ref.call))])
; `: base(...)` and `: this(...)`
(constructor_initializer ["base" "this"] @ref.call)

(object_creation_expression type: [
  (identifier) @ref.instantiate
  (generic_name (identifier) @ref.instantiate)
  (qualified_name name: (identifier) @ref.instantiate)
  (qualified_name name: (generic_name (identifier) @ref.instantiate))])
; `new(...)` leaves out the type. The server knows which one it is.
(implicit_object_creation_expression "new" @ref.instantiate)

(assignment_expression left: [
  (identifier) @ref.write
  (member_access_expression name: (identifier) @ref.write)
  (conditional_access_expression (member_binding_expression name: (identifier) @ref.write))
  (tuple_expression (argument (identifier) @ref.write))
  (tuple_expression (argument (member_access_expression name: (identifier) @ref.write)))])
(with_initializer (identifier) @ref.write)
; `[Column(Order = 1)]`
(attribute_argument name: (identifier) @ref.write "=")
(postfix_unary_expression [
  (identifier) @ref.write
  (member_access_expression name: (identifier) @ref.write)] ["++" "--"])
(prefix_unary_expression ["++" "--"] [
  (identifier) @ref.write
  (member_access_expression name: (identifier) @ref.write)])

; `class A : B` does not say whether B is a class or an interface. The name decides here, by
; the convention that interfaces start with an I. The engine relabels it once the target is known.
(interface_declaration (base_list [
  (identifier) @ref.extends
  (generic_name (identifier) @ref.extends)
  (qualified_name name: (identifier) @ref.extends)
  (qualified_name name: (generic_name (identifier) @ref.extends))]))
(base_list [
  (identifier) @ref.implements
  (generic_name (identifier) @ref.implements)
  (qualified_name name: (identifier) @ref.implements)
  (qualified_name name: (generic_name (identifier) @ref.implements))]
  (#match? @ref.implements "^I[A-Z]"))
(base_list [
  (identifier) @ref.extends
  (generic_name (identifier) @ref.extends)
  (qualified_name name: (identifier) @ref.extends)
  (qualified_name name: (generic_name (identifier) @ref.extends))])

; `using Some.Namespace` only shortens names, so it is not a reference. These two name a type.
(using_directive "static" [
  (identifier) @ref.import
  (qualified_name name: (identifier) @ref.import)])
(using_directive name: (_) @alias [
  (identifier) @ref.import
  (qualified_name name: (identifier) @ref.import)])

(_ type: [
  (identifier) @ref.type
  (generic_name (identifier) @ref.type)
  (qualified_name name: (identifier) @ref.type)
  (qualified_name name: (generic_name (identifier) @ref.type))])
(_ returns: [
  (identifier) @ref.type
  (generic_name (identifier) @ref.type)
  (qualified_name name: (identifier) @ref.type)
  (qualified_name name: (generic_name (identifier) @ref.type))])
(type_argument_list [
  (identifier) @ref.type
  (generic_name (identifier) @ref.type)
  (qualified_name name: (identifier) @ref.type)
  (qualified_name name: (generic_name (identifier) @ref.type))])
; `x is Order` and `x as Order`
(is_expression right: [
  (identifier) @ref.type
  (generic_name (identifier) @ref.type)
  (qualified_name name: (identifier) @ref.type)
  (qualified_name name: (generic_name (identifier) @ref.type))])
(as_expression right: [(identifier) @ref.type (generic_name (identifier) @ref.type)])
; In `case Order:` the name is a type or a constant.
(constant_pattern [(identifier) @ref.type (generic_name (identifier) @ref.type)])
(explicit_interface_specifier [(identifier) @ref.type (generic_name (identifier) @ref.type)])
(union_case_list [(identifier) @ref.type (generic_name (identifier) @ref.type)])

; What is left are values that are read, and methods that are passed on.
(lvalue_expression/identifier) @ref.read
(lvalue_expression/generic_name (identifier) @ref.read)
(member_access_expression name: [
  (identifier) @ref.read
  (generic_name (identifier) @ref.read)])
(member_binding_expression name: [
  (identifier) @ref.read
  (generic_name (identifier) @ref.read)])
; `order is { Total: > 0 }`
(subpattern . (identifier) @ref.read . ":")
