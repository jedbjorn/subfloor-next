//! DevOps writes to a project's ADM: the bridge between projects. The model
//! names a project handle from the server picture, or a thread it is on; the
//! host checks the chain in src/messages.rs and writes the receipt.
use super::*;

impl Session<'_> {
    pub(super) async fn message(
        &mut self,
        to: Option<String>,
        kind: String,
        body: String,
        thread: Option<Uuid>,
        handles: &Handles,
    ) -> Api<()> {
        // DevOps of one project writes to that project's ADM only.
        let own = self.project.as_ref().map(|p| p.id).filter(|_| to.is_some());
        let project = match to.as_deref() {
            Some(to) if own.is_some() => {
                if !to.eq_ignore_ascii_case("ADM") {
                    return Err(bad("You can write to ADM of this project only."));
                }
                None
            }
            Some(handle) => Some(handles.project(handle)?),
            None if thread.is_some() => None,
            None => return Err(bad("Name a project from the server picture, or a thread.")),
        };
        let sender = crate::messages::Sender::load(&self.app.db, self.run).await?;
        let mut tx = self.begin(None).await?;
        let message = crate::messages::Message {
            to_role: project
                .as_ref()
                .map(|p| p.id)
                .or(own)
                .map(|_| "ADM".to_owned()),
            to_project: project.as_ref().map(|p| p.id).or(own),
            seat: None,
            kind,
            body,
            thread,
            completes: None,
        };
        let sent = crate::messages::send(&mut tx, &sender, message)
            .await
            .map_err(|line| conflict(&line))?;
        let to = match &project {
            Some(p) => format!("ADM of {}", json!(p.name)),
            None => crate::messages::name(&sent.to_role).to_owned(),
        };
        let mut receipt = format!("Sent to {to} on thread {}.", sent.thread);
        if let Some(line) = sent.line {
            receipt = format!("{receipt} {line}");
        }
        self.commit(tx, &receipt).await?;
        crate::inbox::wake_soon();
        Ok(())
    }
}
