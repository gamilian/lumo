use anyhow::{Result, ensure};
use std::path::PathBuf;
#[derive(clap::Subcommand)]
pub enum Maintenance {
    /// 停机查看已导入的旧版资料
    BridgeHistory,
    /// 停机后预览旧 Bridge 副本。导入只保存所选项目路径和离线参考记录，不接管收件。
    Bridge {
        /// 已复制的私有目录，内含 config.json 和 sessions.json
        #[arg(long)]
        source: PathBuf,
        /// 预览返回的摘要，确认后先备份目标数据库
        #[arg(long, requires = "select")]
        apply: Option<String>,
        /// 逗号分隔的预览条目编号
        #[arg(long, requires = "apply", value_delimiter = ',')]
        select: Vec<String>,
    },
}
impl Maintenance {
    pub fn run(self, root: PathBuf) -> Result<()> {
        match self {
            Self::BridgeHistory => println!(
                "{}",
                serde_json::to_string_pretty(&lumo_store::bridge::list(&root)?)?
            ),
            Self::Bridge {
                source,
                apply,
                select,
            } => {
                ensure!(source.is_absolute() && root.is_absolute(), "请提供绝对路径");
                let report = lumo_store::bridge::import(&root, &source, apply.as_deref(), &select)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        }
        Ok(())
    }
}
