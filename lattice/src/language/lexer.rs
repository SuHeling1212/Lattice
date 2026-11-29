use crate::{Error, ErrorKind, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Name(String),
    Number(String),
    Text(String),
    Newline,
    Semicolon,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    LeftBrace,
    RightBrace,
    Comma,
    Dot,
    Hash,
    Plus,
    Increment,
    Minus,
    Decrement,
    Star,
    Slash,
    Percent,
    Bang,
    Assign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    End,
}

#[derive(Clone, Debug)]
pub(super) struct Token {
    pub kind: Kind,
    pub location: (usize, usize),
}

pub(super) fn lex(source: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut lexer = Lexer {
        chars: source.chars().peekable(),
        line: 1,
        column: 1,
    };
    while let Some(&ch) = lexer.chars.peek() {
        let location = (lexer.line, lexer.column);
        lexer.take();
        let kind = match ch {
            ' ' | '\t' | '\r' => continue,
            '\n' => Kind::Newline,
            ';' => Kind::Semicolon,
            '(' => Kind::LeftParen,
            ')' => Kind::RightParen,
            '[' => Kind::LeftBracket,
            ']' => Kind::RightBracket,
            '{' => Kind::LeftBrace,
            '}' => Kind::RightBrace,
            ',' => Kind::Comma,
            '.' => Kind::Dot,
            '#' => Kind::Hash,
            '+' if lexer.accept('+') => Kind::Increment,
            '+' => Kind::Plus,
            '-' if lexer.accept('-') => Kind::Decrement,
            '-' => Kind::Minus,
            '*' => Kind::Star,
            '%' => Kind::Percent,
            '/' if lexer.accept('/') => {
                while lexer.chars.peek().is_some_and(|ch| *ch != '\n') {
                    lexer.take();
                }
                continue;
            }
            '/' => Kind::Slash,
            '=' if lexer.accept('=') => Kind::Equal,
            '=' => Kind::Assign,
            '!' if lexer.accept('=') => Kind::NotEqual,
            '!' => Kind::Bang,
            '<' if lexer.accept('=') => Kind::LessEqual,
            '<' => Kind::Less,
            '>' if lexer.accept('=') => Kind::GreaterEqual,
            '>' => Kind::Greater,
            '"' => Kind::Text(lexer.string(location)?),
            '0'..='9' => {
                let mut number = String::from(ch);
                lexer.digits(&mut number);
                let mut lookahead = lexer.chars.clone();
                if lookahead.next() == Some('.')
                    && lookahead.next().is_some_and(|ch| ch.is_ascii_digit())
                {
                    lexer.take();
                    number.push('.');
                    lexer.digits(&mut number);
                }
                Kind::Number(number)
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let mut name = String::from(ch);
                while lexer
                    .chars
                    .peek()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                {
                    name.push(lexer.take().expect("character just observed"));
                }
                Kind::Name(name)
            }
            _ => {
                return Err(
                    Error::new(ErrorKind::Syntax, format!("unexpected character {ch:?}"))
                        .at(location),
                )
            }
        };
        tokens.push(Token { kind, location });
    }
    tokens.push(Token {
        kind: Kind::End,
        location: (lexer.line, lexer.column),
    });
    Ok(tokens)
}

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
    column: usize,
}

impl Lexer<'_> {
    fn take(&mut self) -> Option<char> {
        let ch = self.chars.next()?;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn accept(&mut self, expected: char) -> bool {
        if self.chars.peek() == Some(&expected) {
            self.take();
            return true;
        }
        false
    }

    fn digits(&mut self, text: &mut String) {
        while self.chars.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            text.push(self.take().expect("digit just observed"));
        }
    }

    fn string(&mut self, location: (usize, usize)) -> Result<String> {
        let mut result = String::new();
        while let Some(ch) = self.take() {
            match ch {
                '"' => return Ok(result),
                '\\' => {
                    let escaped = match self.take() {
                        Some('n') => '\n',
                        Some('r') => '\r',
                        Some('t') => '\t',
                        Some('\\') => '\\',
                        Some('"') => '"',
                        _ => {
                            return Err(
                                Error::new(ErrorKind::Syntax, "invalid string escape").at(location)
                            )
                        }
                    };
                    result.push(escaped);
                }
                _ => result.push(ch),
            }
        }
        Err(Error::new(ErrorKind::Syntax, "unterminated string").at(location))
    }
}
