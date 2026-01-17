# EBNF generator

This crate creates random but deterministic expressions from an EBNF grammar.

TODO
[ ] - write an arithmetic expression validator (for tests)
[ ] - get a parser generator to write a rust parser for the grammar
[ ] - walk the grammar, test that it generates valid expressions (always first alternation, no repetition)
[ ] - add a deterministic RNG to control the walk