; Kotlin colours (the grammar crate ships none). Later patterns win on the same node, and an inner
; node's colour is drawn over its parent's.

(identifier) @variable

[(line_comment) (block_comment) (shebang)] @comment
[(string_literal) (multiline_string_literal) (character_literal)] @string
(escape_sequence) @escape
(interpolation ["$" "${" "}"] @punctuation.special)
[(number_literal) (float_literal)] @number

(user_type (identifier) @type)
(type_parameter (identifier) @type)
(class_declaration name: (identifier) @type)
(object_declaration name: (identifier) @type)
(companion_object name: (identifier) @type)
(type_alias type: (identifier) @type)
(enum_entry (identifier) @constant)

(package_header (qualified_identifier (identifier) @module))
(import (qualified_identifier (identifier) @module))

(parameter (identifier) @variable.parameter)
(class_parameter (identifier) @property)
(value_argument (identifier) @variable.parameter "=")
(navigation_expression (_) (identifier) @property)

(function_declaration name: (identifier) @function)
(call_expression . (identifier) @function)
(call_expression . (navigation_expression (_) (identifier) @function.method))

[(annotation) (file_annotation)] @attribute
(label) @label
[(this_expression) (super_expression)] @variable.builtin
((identifier) @variable.builtin (#eq? @variable.builtin "it"))
((identifier) @boolean (#match? @boolean "^(true|false)$"))
((identifier) @constant.builtin (#eq? @constant.builtin "null"))

[
  (class_modifier) (function_modifier) (inheritance_modifier) (member_modifier) (parameter_modifier)
  (platform_modifier) (property_modifier) (reification_modifier) (variance_modifier) (visibility_modifier)
] @keyword
[
  "as" "as?" "by" "catch" "class" "companion" "constructor" "do" "else" "finally" "for" "fun" "get" "if"
  "import" "in" "!in" "init" "interface" "is" "!is" "object" "package" "return" "set" "throw" "try"
  "typealias" "val" "var" "when" "where" "while"
] @keyword

[
  "=" "+=" "-=" "*=" "/=" "%=" "==" "===" "!=" "!==" "<" "<=" ">" ">=" "+" "-" "*" "/" "%" "++" "--"
  "&&" "||" "!" "!!" "?:" ".." "..<" "->"
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["." "," ";" ":" "::" "?."] @punctuation.delimiter
