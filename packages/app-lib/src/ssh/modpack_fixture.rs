use super::tests::Fixture;
use crate::api::ssh_content::SshWorkspace;
use crate::modpack_history::model::ContentItem;

/// The SFTP fixture of the SSH tests, with what the modpack tests add.
pub(super) struct SftpFixture(Fixture);

impl std::ops::Deref for SftpFixture {
    type Target = Fixture;

    fn deref(&self) -> &Fixture {
        &self.0
    }
}

impl SftpFixture {
    pub async fn new() -> Self {
        Self(Fixture::new().await)
    }

    pub fn read(&self, relative: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(relative)).ok()
    }

    pub fn remove(&self, relative: &str) {
        std::fs::remove_file(self.path(relative)).unwrap();
    }

    pub fn workspace(&self, content: Vec<ContentItem>) -> SshWorkspace {
        SshWorkspace::new(self.client.clone(), content)
    }
}
