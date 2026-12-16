//! One check: ask GitHub for its releases and, if there is a newer one, download it, verify
//! it and stage it. Runs on a worker thread and may take its time.

use std::sync::atomic::{AtomicBool, Ordering};

use rocky_core::update::feed::{is_listed, parse_checksum_file};
use rocky_core::update::{
    Digest, EXE_ASSET, Journal, Release, SUM_ASSET, Source, UpdateState, Url, Version, pick_release,
};

use super::flow::{self, Download, Paths, StageError};
use super::machine::Machine;
use crate::release::version_line;

/// The release list is a few KB per release.
const LIST_LIMIT: usize = 2 * 1024 * 1024;
const SUM_LIMIT: usize = 4 * 1024;
/// GitHub needs one redirect for an asset.
const MAX_HOPS: usize = 5;

/// An HTTP answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// The `Location` header.
    pub location: Option<String>,
    /// The `Content-Length` header.
    pub length: Option<u64>,
    pub body: Vec<u8>,
}

/// The network.
pub trait Net {
    /// One anonymous GET. Never follows a redirect, sends no cookies and no credentials,
    /// and fails when the body is longer than `limit`.
    fn get(&self, url: &Url, limit: usize) -> Result<Reply, String>;
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    UpToDate,
    /// This version is staged.
    Ready(Version),
    /// This version exists, but the folder is not ours to write to.
    ByHand(Version),
}

/// Why a check found nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No (complete) answer, or no place to put it. Try again later.
    Unreachable(String),
    /// There is a release, but it is not what it claims to be.
    Rejected(String),
}

pub struct Checker<'a, M, N> {
    pub m: &'a M,
    pub net: &'a N,
    pub source: Source,
    pub paths: &'a Paths,
    pub me: &'a Version,
    /// Set when Rocky is quitting: stop at the next opportunity.
    pub cancel: &'a AtomicBool,
}

impl<M: Machine, N: Net> Checker<'_, M, N> {
    /// Look for a newer release. `manual`: the human asked, so a version that did not work
    /// the last time gets another chance, and what is found is installed even with
    /// automatic updates off.
    pub fn check(&self, manual: bool, state: &mut UpdateState) -> Result<Found, Trouble> {
        let list = self.release_list()?;
        let staged = self.still_staged(&list);
        let floor = if manual {
            None
        } else {
            state.failed_version.as_ref()
        };
        let above = floor.max(staged.as_ref().map(|j| &j.to));
        let Some(release) = pick_release(&list, self.me, above).map_err(|e| self.unreachable(e))?
        else {
            return Ok(match staged {
                Some(journal) => {
                    let version = journal.to.clone();
                    if manual {
                        flow::request(self.m, self.paths, journal);
                    }
                    Found::Ready(version)
                }
                None => Found::UpToDate,
            });
        };
        let version = release.version.clone();
        if !self.m.may_replace(&self.paths.exe, &self.paths.dir) {
            self.m.log(&format!(
                "{version} is out, but {} cannot be replaced by this user",
                self.paths.exe.display()
            ));
            return Ok(Found::ByHand(version));
        }
        self.download(&release)
            .and_then(|(exe, digest)| self.install(&version, &exe, digest, manual, state))
            // Leave the folder as it was; an older update may still be waiting in it.
            .inspect_err(|_| flow::tidy(self.m, self.paths))?;
        self.m
            .log(&format!("{version} is ready for the next start"));
        Ok(Found::Ready(version))
    }

    /// The update that is already waiting, unless its release was withdrawn since.
    fn still_staged(&self, list: &str) -> Option<Journal> {
        let journal = self.paths.staged(self.m, self.me)?;
        if is_listed(list, &journal.to) {
            return Some(journal);
        }
        self.m
            .log(&format!("{} was withdrawn; dropping it", journal.to));
        let _ = self.m.remove(&self.paths.journal());
        flow::tidy(self.m, self.paths);
        None
    }

    /// What GitHub's API says about this repository's releases.
    pub fn release_list(&self) -> Result<String, Trouble> {
        let list = self.fetch(&self.source.releases_url(), LIST_LIMIT)?;
        Ok(String::from_utf8_lossy(&list).into_owned())
    }

    /// The exe of `release`, exactly as published. In memory: it is small, and what has not
    /// been verified has no business on the disk.
    pub fn download(&self, release: &Release) -> Result<(Vec<u8>, Digest), Trouble> {
        let reject = |why: String| self.reject(&release.version, why);
        let tag = release.version.tag();
        let sum = self.fetch(&self.source.asset_url(&tag, SUM_ASSET), SUM_LIMIT)?;
        let digest = parse_checksum_file(&String::from_utf8_lossy(&sum), EXE_ASSET)
            .ok_or_else(|| reject(format!("no checksum for {EXE_ASSET} in {SUM_ASSET}")))?;
        if release.exe_digest.is_some_and(|d| d != digest) {
            return Err(reject(format!(
                "{SUM_ASSET} and GitHub disagree about the checksum"
            )));
        }
        let size = usize::try_from(release.exe_size).unwrap_or(usize::MAX);
        let exe = self.fetch(&self.source.asset_url(&tag, EXE_ASSET), size)?;
        if exe.len() != size {
            return Err(
                self.unreachable(format!("got {} of {size} bytes of {EXE_ASSET}", exe.len()))
            );
        }
        let got = self
            .m
            .sha256(&exe)
            .map_err(|e| self.unreachable(format!("SHA-256: {e}")))?;
        if got != digest {
            return Err(reject(format!("SHA-256 is {got}, published is {digest}")));
        }
        Ok((exe, digest))
    }

    fn install(
        &self,
        version: &Version,
        exe: &[u8],
        digest: Digest,
        manual: bool,
        state: &mut UpdateState,
    ) -> Result<(), Trouble> {
        let new = Download {
            version,
            bytes: exe,
            digest,
            says: &version_line(&version.to_string()),
        };
        flow::stage(self.m, self.paths, self.me, new, manual).map_err(|e| match e {
            StageError::Disk(e) => self.unreachable(e),
            StageError::BadExe(e) => {
                // As published, and it does not work here: another try will not help.
                state.blame(version.clone());
                self.reject(version, e)
            }
        })
    }

    fn reject(&self, version: &Version, why: String) -> Trouble {
        self.m.log(&format!("{version} rejected: {why}"));
        Trouble::Rejected(why)
    }

    fn unreachable(&self, why: String) -> Trouble {
        self.m.log(&format!("check failed: {why}"));
        Trouble::Unreachable(why)
    }

    /// GET `url`, following redirects to allowed places only. Complete bodies only.
    fn fetch(&self, url: &Url, limit: usize) -> Result<Vec<u8>, Trouble> {
        let mut url = url.clone();
        for _ in 0..=MAX_HOPS {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(self.unreachable("Rocky is quitting".to_owned()));
            }
            if !self.source.allows(&url) {
                return Err(self.unreachable(format!("{url} is no place for updates")));
            }
            let reply = self
                .net
                .get(&url, limit)
                .map_err(|e| self.unreachable(format!("{url}: {e}")))?;
            match reply.status {
                200 => {
                    let got = reply.body.len() as u64;
                    return match reply.length {
                        Some(length) if length != got => Err(self
                            .unreachable(format!("{url}: cut off after {got} of {length} bytes"))),
                        _ => Ok(reply.body),
                    };
                }
                301 | 302 | 303 | 307 | 308 => {
                    let target = reply.location.unwrap_or_default();
                    url = Url::parse(&target).ok_or_else(|| {
                        self.unreachable(format!("{url}: redirect to nowhere sensible"))
                    })?;
                }
                // 403 and 429 are GitHub's rate limits (60 requests an hour per address).
                status => return Err(self.unreachable(format!("{url}: HTTP {status}"))),
            }
        }
        Err(self.unreachable(format!("{url}: too many redirects")))
    }
}
