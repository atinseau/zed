//! Use the same nbformat reader as Desktop for validation. Keep the original JSON
//! tree so that changing one cell never drops unknown metadata or MIME bundles.
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Book {
    root: Value,
    newline: bool,
}

pub fn multiline(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => parts.iter().map(Value::as_str).collect(),
        _ => None,
    }
}

fn new_cell(markdown: bool, with_id: bool) -> Value {
    let mut cell =
        json!({"cell_type":if markdown{"markdown"}else{"code"},"metadata":{},"source":[]});
    if with_id {
        cell["id"] = uuid::Uuid::new_v4().simple().to_string().into();
    }
    if !markdown {
        cell["outputs"] = json!([]);
        cell["execution_count"] = Value::Null;
    }
    cell
}

impl Book {
    pub fn new_file() -> String {
        Self {
            root:json!({"nbformat":4,"nbformat_minor":5,
                "metadata":{"kernelspec":{"display_name":"Python 3","language":"python","name":"python3"}},
                "cells":[new_cell(false,true)]}),
            newline:true,
        }.encode()
    }

    pub fn parse(text: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(text)?;
        ensure!(
            root["nbformat"] == 4 && root["metadata"].is_object(),
            "Notebook v4 requis"
        );
        let minor = root["nbformat_minor"]
            .as_u64()
            .context("Version du notebook absente")?;
        let cells = root["cells"].as_array().context("Cellules absentes")?;
        let mut ids = HashSet::new();
        for cell in cells {
            if minor >= 5 || cell.get("id").is_some() {
                let id = cell["id"]
                    .as_str()
                    .context("Identifiant de cellule absent")?;
                ensure!(
                    nbformat::v4::CellId::new(id).is_ok() && ids.insert(id),
                    "Identifiant de cellule invalide ou dupliqué"
                );
            }
            ensure!(
                cell["metadata"].is_object() && multiline(&cell["source"]).is_some(),
                "Cellule invalide"
            );
            match cell["cell_type"].as_str() {
                Some("code") => ensure!(cell["outputs"].is_array(), "Sorties invalides"),
                Some("markdown" | "raw") => {}
                _ => anyhow::bail!("Type de cellule inconnu"),
            }
        }
        let _ = nbformat::parse_notebook(text).context("Notebook incompatible")?;
        Ok(Self {
            root,
            newline: text.ends_with('\n'),
        })
    }

    pub fn encode(&self) -> String {
        let mut text = serde_json::to_string_pretty(&self.root).expect("JSON value");
        if text.len() > 2 * 1024 * 1024 - 1 {
            text = self.root.to_string()
        }
        if self.newline {
            text.push('\n')
        }
        text
    }
    pub fn cells(&self) -> &[Value] {
        self.root["cells"].as_array().unwrap()
    }
    fn cells_mut(&mut self) -> &mut Vec<Value> {
        self.root["cells"].as_array_mut().unwrap()
    }
    pub fn python(&self) -> bool {
        let meta = &self.root["metadata"];
        let spec = &meta["kernelspec"];
        let languages = [
            spec["language"].as_str(),
            meta["language_info"]["name"].as_str(),
        ];
        if languages.iter().any(Option::is_some) {
            return languages
                .into_iter()
                .flatten()
                .all(|s| s.eq_ignore_ascii_case("python"));
        }
        spec["name"]
            .as_str()
            .is_none_or(|n| n.to_ascii_lowercase().starts_with("python"))
    }
    pub fn source(&self, index: usize) -> Option<String> {
        multiline(&self.cells().get(index)?["source"])
    }
    pub fn set_source(&mut self, index: usize, text: &str) -> Result<()> {
        let cell = self.cells_mut().get_mut(index).context("Cellule absente")?;
        cell["source"] = if cell["source"].is_string() {
            Value::String(text.to_owned())
        } else {
            Value::Array(text.split_inclusive('\n').map(Value::from).collect())
        };
        Ok(())
    }
    pub fn add(&mut self, index: usize, markdown: bool) -> usize {
        let id = self.root["nbformat_minor"].as_u64().unwrap() >= 5;
        let at = index.saturating_add(1).min(self.cells().len());
        self.cells_mut().insert(at, new_cell(markdown, id));
        at
    }
    pub fn delete(&mut self, index: usize) -> usize {
        if index < self.cells().len() {
            self.cells_mut().remove(index);
        }
        index.min(self.cells().len().saturating_sub(1))
    }
    pub fn move_cell(&mut self, index: usize, by: isize) -> usize {
        let to = index.saturating_add_signed(by);
        if index < self.cells().len() && to < self.cells().len() {
            self.cells_mut().swap(index, to);
            to
        } else {
            index
        }
    }
    pub fn clear(&mut self) {
        for cell in self
            .cells_mut()
            .iter_mut()
            .filter(|c| c["cell_type"] == "code")
        {
            cell["outputs"] = json!([]);
            cell["execution_count"] = Value::Null;
        }
    }
    pub fn runnable(&self, only: Option<usize>) -> Result<Vec<(usize, String)>> {
        ensure!(
            self.python(),
            "Le noyau disponible nécessite un notebook Python"
        );
        let mut batch = Vec::new();
        for (i, c) in self.cells().iter().enumerate() {
            if only.is_none_or(|n| n == i) && c["cell_type"] == "code" {
                let source = self.source(i).context("Source absente")?;
                if !source.trim().is_empty() {
                    batch.push((i, source))
                }
            }
        }
        ensure!(
            batch.len() <= 32,
            "Sélectionnez au maximum 32 cellules de code"
        );
        Ok(batch)
    }
    pub fn record(&mut self, index: usize, count: u64, outputs: Vec<Value>) -> Result<()> {
        let cell = self.cells_mut().get_mut(index).context("Cellule absente")?;
        ensure!(cell["cell_type"] == "code", "Type de cellule modifié");
        cell["execution_count"] = count.into();
        cell["outputs"] = outputs.into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notebook_preserves_metadata_mime_and_attachments() {
        let mut book = Book::parse(&Book::new_file()).unwrap();
        book.root["metadata"]["vendor"] = json!({"x":42});
        book.root["future"] = json!([false]);
        book.record(0,7,vec![json!({"output_type":"display_data","metadata":{},"data":{"text/plain":"graph","application/vnd.demo+json":{"a":1}}})]).unwrap();
        let code = book.cells()[0].clone();
        book.add(0, true);
        book.cells_mut()[1]["attachments"] = json!({"image.png":{"image/png":"AAAA"}});
        book.set_source(1, "# Été 🍎\nLigne 2").unwrap();
        assert_eq!(book.move_cell(1, -1), 0);
        let copy = Book::parse(&book.encode()).unwrap();
        assert_eq!(copy.cells()[1], code);
        assert_eq!(copy.root["metadata"]["vendor"]["x"], 42);
        assert_eq!(copy.root["future"], json!([false]));
        assert_eq!(
            copy.cells()[0]["attachments"],
            book.cells()[0]["attachments"]
        );
        assert_eq!(copy.source(0).unwrap(), "# Été 🍎\nLigne 2");
    }
    #[test]
    fn notebook_legacy_empty_and_order() {
        let mut b =
            Book::parse(r#"{"nbformat":4,"nbformat_minor":4,"metadata":{},"cells":[]}"#).unwrap();
        assert_eq!(b.add(0, false), 0);
        b.set_source(0, "x=41").unwrap();
        b.add(0, true);
        b.set_source(1, "never_run()").unwrap();
        b.add(1, false);
        b.set_source(2, "x+1").unwrap();
        b.cells_mut()[2]["source"] = json!("x+1");
        assert_eq!(
            b.runnable(None).unwrap(),
            vec![(0, "x=41".into()), (2, "x+1".into())]
        );
        b.record(2,2,vec![json!({"output_type":"execute_result","execution_count":2,"data":{"text/plain":"42"},"metadata":{}})]).unwrap();
        let mut copy = Book::parse(&b.encode()).unwrap();
        assert_eq!(copy.cells()[2]["execution_count"], 2);
        copy.clear();
        assert!(copy.cells()[2]["execution_count"].is_null());
        assert_eq!(copy.delete(2), 1);
        assert_eq!(copy.delete(1), 0);
        assert_eq!(copy.delete(0), 0);
        assert!(copy.cells().is_empty());
    }
    #[test]
    fn notebook_invalid_and_foreign_kernel() {
        assert!(Book::parse("not json").is_err());
        let mut b = Book::parse(&Book::new_file()).unwrap();
        b.root["metadata"]["kernelspec"]["language"] = "julia".into();
        assert!(b.runnable(None).is_err());
        let duplicate = b.cells()[0].clone();
        b.cells_mut().push(duplicate);
        assert!(Book::parse(&b.encode()).is_err());
        b.cells_mut()[1]["source"] = json!(["abc", 42]);
        assert!(Book::parse(&b.encode()).is_err());
    }
}
