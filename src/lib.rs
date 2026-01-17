pub fn parse_grammar(grammar: &str) {
    let result = ebnf::get_grammar(grammar).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

    #[test]
    fn it_works() {
        parse_grammar(GRAMMAR);
    }
}
