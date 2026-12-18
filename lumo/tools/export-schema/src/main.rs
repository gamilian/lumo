#![recursion_limit = "256"]
use lumo_wire::*;
use schemars::{JsonSchema, generate::SchemaSettings};
fn schema<T: JsonSchema>(input: bool) -> schemars::Schema {
    let base = SchemaSettings::draft07();
    let settings = if input {
        base.for_deserialize()
    } else {
        base.for_serialize()
    };
    settings.into_generator().into_root_schema_for::<T>()
}
fn main() {
    println!(
        "{}",
        serde_json::json!({
            "FeishuConnection":schema::<FeishuConnection>(false),
            "ConnectionControl":schema::<ConnectionControl>(true),
            "ReplayLinks":schema::<ReplayLinks>(false),
            "UpdateReplayLink":schema::<UpdateReplayLink>(true),
            "ReplayLinkReceipt":schema::<ReplayLinkReceipt>(false),
            "RestartReplay":schema::<RestartReplay>(true),
            "ReplayStarted":schema::<ReplayStarted>(false),
            "ReplyReports":schema::<ReplyReports>(false),
            "LiveInbox":schema::<LiveInbox>(false),
            "ReplayInbox": schema::<ReplayInbox>(false),
            "ReviewReplay": schema::<ReviewReplay>(true),
            "ReplayReceipt": schema::<ReplayReceipt>(false),
            "TreeQuery":schema::<TreeQuery>(true),
            "TreeList":schema::<TreeList>(false),
            "ConfirmCleanup":schema::<ConfirmCleanup>(true),
            "CleanupReceipt":schema::<CleanupReceipt>(false),
            "TerminalCommand":schema::<TerminalCommand>(true),
            "TerminalView":schema::<TerminalView>(false),
            "LastTerminal":schema::<LastTerminal>(false),
            "AttachTerminal":schema::<AttachTerminal>(true),
            "Pair": schema::<Pair>(true),
            "ForkPreview":schema::<ForkPreview>(false),
            "HandoffPreview":schema::<HandoffPreview>(false),
            "ModelQuery":schema::<ModelQuery>(true),
            "ModelList":schema::<ModelList>(false),
            "AgentList":schema::<AgentList>(false),
            "RecipientView":schema::<RecipientView>(false),
            "CloseRequest": schema::<CloseRequest>(true),
            "RequestStatus": schema::<RequestStatus>(false),
            "AddProject": schema::<AddProject>(true),
            "Hello": schema::<Hello>(false),
            "DefaultsList": schema::<DefaultsList>(false),
            "SaveDefaults": schema::<SaveDefaults>(true),
            "Settings": schema::<Settings>(false),
            "Directories": schema::<Directories>(false),
            "NativeQuery":schema::<NativeQuery>(true),
            "NativeList":schema::<NativeList>(false),
            "SkillQuery":schema::<SkillQuery>(true),
            "SkillCatalog":schema::<SkillCatalog>(false),
            "AttachmentPreview":schema::<AttachmentPreview>(true),
            "UploadAttachment":schema::<UploadAttachment>(true),
            "ProjectFile":schema::<ProjectFile>(false),
            "ReadFiles": schema::<ReadFiles>(true),
            "PreviewPush":schema::<PreviewPush>(true),
            "PushPreview":schema::<PushPreview>(false),
            "ConfirmPush":schema::<ConfirmPush>(true),
            "PushReceipt":schema::<PushReceipt>(false),
            "LastPush":schema::<LastPush>(false),
            "StageChange":schema::<StageChange>(true),
            "StageReceipt":schema::<StageReceipt>(false),
            "LastStage":schema::<LastStage>(false),
            "PreviewCommit": schema::<PreviewCommit>(true),
            "ConfirmCommit": schema::<ConfirmCommit>(true),
            "CommitPreview": schema::<CommitPreview>(false),
            "CommitReceipt": schema::<CommitReceipt>(false),
            "LastCommit": schema::<LastCommit>(false),
            "ReadChanges": schema::<ReadChanges>(true),
            "GitChanges": schema::<GitChanges>(false),
            "FilePage": schema::<FilePage>(false),
            "SetupConfigView":schema::<SetupConfigView>(false),
            "SaveSetup":schema::<SaveSetup>(true),
            "SetupReceipt":schema::<SetupReceipt>(false),
            "RepositoryList":schema::<RepositoryList>(false),
            "Receipt": schema::<Receipt>(false),
            "Problem": schema::<Problem>(false),
            "TaskCommand": schema::<TaskCommand>(true),
            "TaskReceipt": schema::<TaskReceipt>(false),
            "Board": schema::<Board>(false),
            "Watch": schema::<Watch>(true),
            "Ack": schema::<Ack>(true),
            "SnapshotPart": schema::<SnapshotPart>(false)
        })
    );
}
