; Components start with a capital letter. `<div>` is not a reference to our code.
((jsx_opening_element name: (identifier) @ref.render) (#match? @ref.render "^[A-Z]"))
((jsx_self_closing_element name: (identifier) @ref.render) (#match? @ref.render "^[A-Z]"))
(jsx_opening_element name: (member_expression property: (property_identifier) @ref.render))
(jsx_self_closing_element name: (member_expression property: (property_identifier) @ref.render))
