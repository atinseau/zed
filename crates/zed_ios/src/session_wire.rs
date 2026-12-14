//! Length-prefixed controls and events for long-lived paired SSH sessions.
use super::*;
use futures::{SinkExt, channel::mpsc};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc as controls,
};

pub(crate) trait Message: serde::de::DeserializeOwned {
    fn complete(&self) -> bool;
}
pub(crate) struct Request<E> {
    pub data: Vec<u8>,
    pub events: mpsc::Sender<E>,
    pub commands: controls::Receiver<Value>,
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> Result<()> {
    ensure!(data.len() <= 65536, "Requête SSH trop longue");
    writer.write_u32(data.len() as u32).await?;
    writer.write_all(data).await?;
    writer.flush().await?;
    Ok(())
}

impl<E: Message> Request<E> {
    pub(crate) async fn exchange(
        mut self,
        stream: impl AsyncRead + AsyncWrite + Unpin,
    ) -> Result<Reply> {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let write = async {
            send(&mut writer, &self.data).await?;
            while let Some(cmd) = self.commands.recv().await {
                send(&mut writer, &serde_json::to_vec(&cmd)?).await?;
            }
            anyhow::Ok(Reply::SessionComplete)
        };
        let read = async {
            loop {
                let size = reader
                    .read_u32()
                    .await
                    .context("Connexion SSH interrompue")? as usize;
                ensure!((1..=1048576).contains(&size), "Réponse SSH incorrecte");
                let mut bytes = vec![0; size];
                reader.read_exact(&mut bytes).await?;
                let event: E = serde_json::from_slice(&bytes)?;
                let done = event.complete();
                self.events.send(event).await?;
                if done {
                    return anyhow::Ok(Reply::SessionComplete);
                }
            }
        };
        tokio::select! {
            result=write=>result,
            result=read=>result,
            _=tokio::time::sleep(std::time::Duration::from_secs(1810))=>anyhow::bail!("Délai SSH dépassé")
        }
    }
}
