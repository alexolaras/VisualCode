; Components start with a capital letter. `<div>` is not a reference to our code.
((jsx_opening_element name: (identifier) @ref.render) (#match? @ref.render "^[A-Z]"))
((jsx_self_closing_element name: (identifier) @ref.render) (#match? @ref.render "^[A-Z]"))
; Attributes set the properties of a component. In `<Menu.Item>`, the menu is ours even if the item
; comes from a library.
(jsx_opening_element
  name: [(identifier) @_component (member_expression)]
  attribute: (jsx_attribute . (property_identifier) @ref.write)
  (#match? @_component "^[A-Z]"))
(jsx_self_closing_element
  name: [(identifier) @_component (member_expression)]
  attribute: (jsx_attribute . (property_identifier) @ref.write)
  (#match? @_component "^[A-Z]"))
(jsx_opening_element name: (member_expression object: [
  (identifier) @ref.read
  (member_expression object: (identifier) @ref.read)]))
(jsx_self_closing_element name: (member_expression object: [
  (identifier) @ref.read
  (member_expression object: (identifier) @ref.read)]))
; Closing tags only repeat the opening ones.
(jsx_closing_element name: (member_expression property: (property_identifier) @ignore))
(jsx_closing_element name: (member_expression
  object: (member_expression property: (property_identifier) @ignore)))
(jsx_opening_element name: (member_expression property: (property_identifier) @ref.render))
(jsx_self_closing_element name: (member_expression property: (property_identifier) @ref.render))
