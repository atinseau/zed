use super::*;
use git2::{Oid, RemoteCallbacks};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    All,
    Fetch,
    Pull,
    Push,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Destination {
    pub name: String,
    pub url: Option<String>,
    pub target: String,
    pub known: Option<String>,
    pub ahead: Option<usize>,
    pub behind: Option<usize>,
}
#[derive(Serialize, Deserialize)]
pub struct Panel {
    pub mode: Mode,
    pub head: Option<String>,
    pub remotes: Vec<Destination>,
    pub notice: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Transfer {
    pub mode: Mode,
    pub destination: Destination,
    #[serde(default)]
    pub dirty: Vec<String>,
    #[serde(default)]
    pub auth: String,
}
impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfer")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        && branches::validate(name).is_ok()
}
pub(super) fn panel(repo: &Repository, current: &Report, mode: Mode) -> Result<Panel> {
    let mut remotes = Vec::new();
    let local = format!("refs/heads/{}", current.branch);
    let upstream = repo.branch_upstream_remote(&local).ok();
    for name in repo.remotes()?.iter().flatten().flatten().take(64) {
        if !valid(name) {
            continue;
        }
        let remote = repo.find_remote(name)?;
        // Never put inline credentials, file URLs or rewritten destinations into a report.
        let url = remote
            .url()
            .ok()
            .filter(|s| {
                http::check(s).is_ok() && remote.pushurl_bytes().is_none_or(|v| v == s.as_bytes())
            })
            .map(str::to_owned);
        let target = if upstream.as_ref().and_then(|s| s.as_str().ok()) == Some(name) {
            repo.branch_upstream_merge(&local).ok().and_then(|s| {
                s.as_str()
                    .ok()?
                    .strip_prefix("refs/heads/")
                    .map(str::to_owned)
            })
        } else {
            None
        }
        .unwrap_or_else(|| current.branch.clone());
        let known = repo
            .find_reference(&format!("refs/remotes/{name}/{target}"))
            .ok()
            .and_then(|r| r.target());
        let counts = current
            .head
            .zip(known)
            .and_then(|(a, b)| repo.graph_ahead_behind(a, b).ok());
        remotes.push(Destination {
            name: name.into(),
            url,
            target,
            known: known.map(|v| v.to_string()),
            ahead: counts.map(|v| v.0),
            behind: counts.map(|v| v.1),
        });
    }
    Ok(Panel {
        head: current.head.map(|v| v.to_string()),
        mode,
        remotes,
        notice: String::new(),
    })
}

pub(super) fn add(repo: &Repository, name: &str, url: &str) -> Result<Report> {
    ensure!(valid(name), "Nom du distant invalide");
    http::check(url)?;
    ensure!(repo.remotes()?.len() < 64, "Limite de 64 distants");
    let probe = repo.remote_anonymous(url)?;
    ensure!(
        probe.url()? == url && probe.pushurl()?.is_none(),
        "Réécriture de destination refusée"
    );
    repo.remote(name, url)
        .context("Impossible de créer le distant")?;
    result(repo, vec![], "Distant ajouté".into())
}
fn result(repo: &Repository, paths: Vec<String>, notice: String) -> Result<Report> {
    let mut report = snapshot(repo)?;
    let mut p = panel(repo, &report, Mode::All)?;
    p.notice = notice;
    report.sync = Some(p);
    report.switched_paths = paths;
    Ok(report)
}

pub(super) fn run(repo: &Repository, current: &Report, t: Transfer) -> Result<Report> {
    let d = &t.destination;
    ensure!(
        panel(repo, current, t.mode)?.remotes.contains(d),
        "Distant modifié. Actualisez Git."
    );
    let url = d
        .url
        .as_deref()
        .context("Ce distant nécessite une URL HTTPS sans identifiants")?;
    branches::validate(&d.target)?;
    let tracking = format!("refs/remotes/{}/{}", d.name, d.target);
    let branch = format!("refs/heads/{}", d.target);
    ensure!(t.mode != Mode::All, "Choisissez une opération");
    if t.mode == Mode::Push {
        let local = current.head.context("Créez un commit avant de publier")?;
        let known = d.known.as_deref().map(Oid::from_str).transpose()?;
        if let Some(old) = known {
            ensure!(old != local, "Branche déjà à jour");
            ensure!(
                repo.graph_descendant_of(local, old)?,
                "Intégrez les commits distants avant de publier"
            );
        }
        let src = format!("refs/heads/{}", current.branch);
        let mut accepted = false;
        http::with_remote(repo, url, &t.auth, |remote| {
            let mut callbacks = RemoteCallbacks::new();
            callbacks.push_negotiation(|updates| {
                if updates.len() != 1
                    || updates[0].dst() != local
                    || updates[0].src() != known.unwrap_or(Oid::ZERO_SHA1)
                    || updates[0].src_refname_bytes() != src.as_bytes()
                    || updates[0].dst_refname_bytes() != branch.as_bytes()
                {
                    return Err(git2::Error::from_str(
                        "La branche distante a changé. Récupérez les références.",
                    ));
                }
                Ok(())
            });
            callbacks.push_update_reference(|reference, status| {
                accepted = reference == branch && status.is_none();
                Ok(())
            });
            let mut opts = git2::PushOptions::new();
            opts.remote_callbacks(callbacks);
            remote
                .push(&[format!("{src}:{branch}")], Some(&mut opts))
                .context("Envoi refusé ou interrompu. Vérifiez le distant avant de réessayer.")?;
            Ok(())
        })?;
        ensure!(
            accepted,
            "Envoi non confirmé. Vérifiez la branche distante."
        );
        repo.reference_matching(
            &tracking,
            local,
            true,
            known.unwrap_or(Oid::ZERO_SHA1),
            "update by push",
        )
        .context("Envoi accepté. Actualisez le suivi local.")?;
        return result(repo, vec![], format!("Publié · {}/{}", d.name, d.target));
    }
    // A configured fetch refspec must never be able to change local branches.
    let advertised = http::with_remote(repo, url, &t.auth, |remote| {
        let mut callbacks = RemoteCallbacks::new();
        callbacks.transfer_progress(|p| {
            p.total_objects() <= 100000 && p.received_bytes() <= 64 * 1024 * 1024
        });
        let mut opts = git2::FetchOptions::new();
        opts.remote_callbacks(callbacks)
            .download_tags(git2::AutotagOption::None)
            .update_fetchhead(false)
            .prune(git2::FetchPrune::Off);
        remote
            .fetch(
                &[format!("+refs/heads/*:refs/remotes/{}/*", d.name)],
                Some(&mut opts),
                None,
            )
            .context(
                "Récupération HTTPS impossible. Vérifiez l’adresse, le réseau et les accès.",
            )?;
        Ok(remote
            .list()?
            .iter()
            .find(|r| r.name() == branch)
            .map(|r| r.oid()))
    })?;
    if t.mode == Mode::Fetch {
        return result(repo, vec![], format!("Références récupérées · {}", d.name));
    }
    let tip = advertised.context("Branche absente du distant")?;
    ensure!(
        repo.find_reference(&tracking)?.target() == Some(tip),
        "Suivi distant modifié"
    );
    let fresh = snapshot(repo)?;
    ensure!(
        fresh.revision == current.revision && repo.state() == git2::RepositoryState::Clean,
        "Le dossier a changé pendant le transfert. Actualisez Git."
    );
    let paths = branches::fast_forward(repo, &fresh, &t.dirty, tip)?;
    result(repo, paths, format!("Branche à jour · {}", current.branch))
}
