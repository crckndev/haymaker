use crate::Result;
use std::str::FromStr;

/// `--name value` options in any order, plus plain values.
pub struct Args {
    rest: Vec<String>,
}

impl Args {
    pub fn from_env() -> Self {
        Self {
            rest: std::env::args().skip(1).collect(),
        }
    }

    pub fn add(&mut self, more: &[&str]) {
        self.rest.extend(more.iter().map(|&s| s.to_owned()));
    }

    pub fn command(&mut self) -> Option<String> {
        (!self.rest.is_empty()).then(|| self.rest.remove(0))
    }

    pub fn flag(&mut self, name: &str) -> bool {
        let found = self.rest.iter().position(|a| a == name);
        found.map(|i| self.rest.remove(i)).is_some()
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let i = self.rest.iter().position(|a| a == name)?;
        self.rest.remove(i);
        (i < self.rest.len()).then(|| self.rest.remove(i))
    }

    pub fn all(&mut self, name: &str) -> Vec<String> {
        std::iter::from_fn(|| self.text(name)).collect()
    }

    pub fn value<T: FromStr>(&mut self, name: &str, default: T) -> Result<T> {
        match self.text(name) {
            Some(text) => text
                .parse()
                .map_err(|_| format!("{name}: cannot read \"{text}\"").into()),
            None => Ok(default),
        }
    }
}
