use super::{Class, Field, Function};
use crate::{Error, ErrorKind, Result, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct Object {
    pub(super) lineage: Arc<[Arc<Class>]>,
    pub(super) values: BTreeMap<String, Value>,
}

impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        self.lineage.len() == other.lineage.len()
            && self
                .lineage
                .iter()
                .zip(other.lineage.iter())
                .all(|(left, right)| Arc::ptr_eq(left, right))
            && self.values == other.values
    }
}

impl Eq for Object {}

impl Object {
    pub fn name(&self) -> &str {
        &self
            .lineage
            .last()
            .expect("a class instance has a class")
            .name
    }

    pub(super) fn field(&self, name: &str, access: Option<&Class>) -> Result<&Field> {
        let (class, field) = self
            .lineage
            .iter()
            .rev()
            .find_map(|class| {
                class
                    .fields
                    .iter()
                    .find(|field| field.name == name)
                    .map(|field| (class, field))
            })
            .ok_or_else(|| unknown_member(name))?;
        check_access(field.private, class, access)?;
        Ok(field)
    }

    pub(super) fn method(
        &self,
        start: usize,
        name: &str,
        arity: usize,
        access: Option<&Class>,
    ) -> Result<Option<(usize, Arc<Function>)>> {
        for (index, class) in self.lineage.iter().enumerate().take(start + 1).rev() {
            if let Some(method) = class
                .methods
                .iter()
                .find(|method| method.name == name && method.parameters.len() == arity)
            {
                check_access(method.private, class, access)?;
                return Ok(Some((index, Arc::clone(method))));
            }
        }
        Ok(None)
    }
}

fn check_access(private: bool, owner: &Class, access: Option<&Class>) -> Result<()> {
    if private && !access.is_some_and(|access| std::ptr::eq(access, owner)) {
        return Err(Error::new(
            ErrorKind::PrivateMember,
            format!("member is private to {}", owner.name),
        ));
    }
    Ok(())
}

pub(super) fn unknown_member(name: &str) -> Error {
    Error::new(ErrorKind::UnknownMethod, format!("unknown member {name}"))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Binding {
    pub scope: usize,
    pub name: String,
}

#[derive(Clone)]
pub(super) enum Slot {
    Value(Value),
    Link(Binding),
}

#[derive(Default)]
pub(super) struct Environment {
    frames: Vec<HashMap<String, Slot>>,
    pub functions: HashMap<(String, usize), Arc<Function>>,
    pub classes: HashMap<String, Arc<Class>>,
}

impl Environment {
    pub fn new() -> Self {
        Self {
            frames: vec![HashMap::new()],
            ..Self::default()
        }
    }

    fn local(&self, name: &str) -> Binding {
        Binding {
            scope: self.frames.len() - 1,
            name: name.into(),
        }
    }

    fn visible(&self, name: &str) -> Binding {
        let local = self.local(name);
        if self.frames[local.scope].contains_key(name) {
            local
        } else {
            Binding {
                scope: 0,
                name: name.into(),
            }
        }
    }

    fn resolve(&self, binding: Binding) -> Result<Binding> {
        self.resolve_avoiding(binding, None)
    }

    fn resolve_avoiding(
        &self,
        mut binding: Binding,
        forbidden: Option<&Binding>,
    ) -> Result<Binding> {
        let mut visited = HashSet::new();
        loop {
            if forbidden == Some(&binding) {
                return Err(Error::new(ErrorKind::LinkCycle, "cyclic variable link"));
            }
            let Some(Slot::Link(next)) = self.frames[binding.scope].get(&binding.name) else {
                return Ok(binding);
            };
            if !visited.insert(binding) {
                return Err(Error::new(ErrorKind::LinkCycle, "cyclic variable link"));
            }
            binding = next.clone();
        }
    }

    pub fn get(&self, name: &str) -> Result<Value> {
        self.load(&self.resolve(self.visible(name))?)
    }

    pub fn load(&self, binding: &Binding) -> Result<Value> {
        match self.frames[binding.scope].get(&binding.name) {
            Some(Slot::Value(value)) => Ok(value.clone()),
            _ => Err(Error::new(
                ErrorKind::UnknownName,
                format!("undefined name {}", binding.name),
            )),
        }
    }

    pub fn assignment(&self, name: &str, nested: bool) -> Result<Binding> {
        self.resolve(if nested {
            self.visible(name)
        } else {
            self.local(name)
        })
    }

    pub fn store(&mut self, binding: Binding, value: Value) {
        self.frames[binding.scope].insert(binding.name, Slot::Value(value));
    }

    pub fn bind(&mut self, name: &str, value: Value) {
        self.store(self.local(name), value);
    }

    pub fn link(&mut self, alias: &str, target: &str) -> Result<()> {
        let alias = self.local(alias);
        let target = self.visible(target);
        let destination = self.resolve_avoiding(target.clone(), Some(&alias))?;
        self.load(&destination)?;
        self.frames[alias.scope].insert(alias.name, Slot::Link(target));
        Ok(())
    }

    pub fn enter(&mut self) {
        self.frames.push(HashMap::new());
    }
    pub fn leave(&mut self) {
        self.frames.pop();
    }

    pub fn replace(&mut self, name: &str, value: Value) -> Option<Slot> {
        self.frames
            .last_mut()
            .expect("global scope")
            .insert(name.into(), Slot::Value(value))
    }

    pub fn restore(&mut self, name: &str, prior: Option<Slot>) {
        let scope = self.frames.last_mut().expect("global scope");
        if let Some(slot) = prior {
            scope.insert(name.into(), slot);
        } else {
            scope.remove(name);
        }
    }
}
