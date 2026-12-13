//! Bounded, binary-safe snapshots for the local and SFTP project panel.
//! Build a complete manifest before creating anything. Children are derived
//! only from validated single-component names; the root never comes from a listing.
use super::{Listing, MAX_ENTRIES, join};
use anyhow::{Result, ensure};
const BYTE_BUDGET: usize = 16 * 1024 * 1024;
pub(crate) const TOO_LARGE: &str = "Copie limitée à 16 Mio et 512 éléments";

#[derive(PartialEq, Eq)]
pub(crate) struct Payload {
    pub bytes: Vec<u8>,
    pub executable: bool,
}
impl Payload {
    pub fn mode(&self) -> u32 {
        if self.executable { 0o700 } else { 0o600 }
    }
}
#[derive(PartialEq, Eq)]
pub(crate) struct Node {
    pub relative: String,
    pub payload: Option<Payload>,
}
impl Node {
    pub fn at(&self, root: &str) -> String {
        if self.relative.is_empty() {
            root.into()
        } else {
            join(root, &self.relative)
        }
    }
}
pub(crate) async fn snapshot(
    root: &str,
    folder: bool,
    list: impl AsyncFn(&str) -> Result<Listing>,
    read: impl AsyncFn(&str, usize) -> Result<Payload>,
) -> Result<Vec<Node>> {
    let mut budget = BYTE_BUDGET;
    let mut stack = vec![(String::new(), folder, 0)];
    let mut nodes = Vec::new();
    while let Some((relative, folder, depth)) = stack.pop() {
        ensure!(depth <= 48, "Arborescence trop profonde");
        let mut node = Node {
            relative,
            payload: None,
        };
        let path = node.at(root);
        if folder {
            let listing = list(&path).await?;
            ensure!(
                listing.count == listing.entries.len() + listing.finder_metadata,
                "Copie interrompue · entrée liée, réservée ou non prise en charge"
            );
            ensure!(
                1 + nodes.len() + stack.len() + listing.entries.len() <= MAX_ENTRIES,
                TOO_LARGE
            );
            let mut last = None;
            let mut children = listing.entries;
            children.sort_unstable_by(|a, b| a.name.cmp(&b.name));
            for entry in children.into_iter().rev() {
                ensure!(last.as_ref() != Some(&entry.name), "Nom reçu en double");
                stack.push((join(&node.relative, &entry.name), entry.folder, depth + 1));
                last = Some(entry.name);
            }
        } else {
            let payload = read(&path, budget).await?;
            ensure!(payload.bytes.len() <= budget, TOO_LARGE);
            budget -= payload.bytes.len();
            node.payload = Some(payload);
        }
        nodes.push(node);
    }
    Ok(nodes)
}

// A binary or oversized copy is still a successful transfer. The verified
// bytes can initialize a fresh text editor without a third network read.
pub(crate) fn preview(mut nodes: Vec<Node>) -> Option<String> {
    if nodes.len() != 1 {
        return None;
    }
    super::decode(nodes.pop()?.payload?.bytes).ok()
}
