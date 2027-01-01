use super::{
    ARCH, CURRENT, Check, OS, Offer, PAGE, install,
    network::{self, Progress, RetryAt},
    package, platform,
};
use crate::{AppWindow, Desktop, P, button, choice, dialog};
use anyhow::{Context, Result, ensure};
use slint::ComponentHandle;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};

pub(crate) const TITLE: &str = "SkillDeck 软件更新";

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking,
    Ready(Check),
    Downloading(Arc<AtomicBool>, Progress),
    Staged(String, install::Staged),
    Installing,
    Failed(String),
}

enum Event {
    Checked(Result<Check>),
    Progress(Progress),
    Staged(Result<(String, install::Staged)>),
    Launched(Result<()>),
}

#[derive(Default)]
pub(crate) struct Updater {
    state: State,
    events: Option<Receiver<Event>>,
}

impl Updater {
    fn run(
        &mut self,
        ui: &AppWindow,
        state: State,
        job: impl FnOnce(&dyn Fn(Event)) -> Event + Send + 'static,
    ) {
        let weak = ui.as_weak();
        let (tx, rx) = mpsc::channel();
        self.state = state;
        self.events = Some(rx);
        std::thread::spawn(move || {
            let send = |event| {
                if tx.send(event).is_ok() {
                    let _ = weak.upgrade_in_event_loop(|ui| {
                        ui.global::<P>().invoke_act("app-event".into(), -1)
                    });
                }
            };
            let done = job(&send);
            send(done);
        });
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Checking | State::Downloading(..) | State::Staged(..) | State::Installing
        )
    }

    pub(crate) fn installing(&self) -> bool {
        matches!(self.state, State::Installing)
    }

    fn offer(&self) -> Result<&Offer> {
        match &self.state {
            State::Ready(Check::Available(o)) => Ok(o),
            _ => anyhow::bail!("请重新检查更新"),
        }
    }
}

impl Progress {
    fn message(self) -> String {
        match self {
            Self::Preparing => "正在复查版本和发布签名…".into(),
            Self::Downloading(n) => format!("正在下载安装包   {n}%"),
            Self::Verifying => "正在验证并解压安装包…".into(),
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Desktop {
    pub(crate) fn refresh_update_badge(&self, ui: &AppWindow) {
        ui.set_update_badge(
            match self.updater.state {
                State::Downloading(..) => "下载中",
                State::Staged(..) => "待重启",
                _ if self.prefs.app_update.has_update() => "有新版",
                _ => "",
            }
            .into(),
        );
    }

    pub(crate) fn show_update(&self, ui: &AppWindow) {
        let pref = &self.prefs.app_update;
        let mut body = format!("当前版本   v{CURRENT}\n\n");
        let mut actions = vec![];
        match &self.updater.state {
            State::Idle => {
                body.push_str("从 GitHub 检查 SkillDeck 最新正式版。不会上传技能、目录或使用记录。")
            }
            State::Checking => {
                body.push_str("正在检查 GitHub 最新正式版…\n关闭此窗口后会继续检查。")
            }
            State::Ready(Check::Current) => body.push_str("已是最新版本。"),
            State::Ready(Check::Ahead(v)) => body.push_str(&format!(
                "GitHub 最新正式版为 v{v}。当前版本较新，无需升级。"
            )),
            State::Ready(Check::Available(o)) => {
                body.push_str(&format!("发现新版本   v{}\n\n{}", o.version, o.notes));
                let can_install =
                    o.signed.is_some() && package::public_key().is_some() && install::supported();
                if can_install {
                    actions.push(choice("下载并验证新版", "app-stage", -1, 2));
                }
                if let Some(asset) = &o.manual {
                    let target = platform(OS, ARCH).unwrap_or_default().replace('-', " ");
                    let format = if asset.name.ends_with(".dmg") {
                        "DMG"
                    } else {
                        "ZIP"
                    };
                    let label = format!(
                        "浏览器下载  ·  {target}  {format}  ·  {:.1} MB",
                        asset.size as f64 / 1e6
                    );
                    actions.push(choice(
                        label,
                        "app-download",
                        -1,
                        if can_install { 1 } else { 2 },
                    ));
                    if !can_install {
                        body.push_str("\n\n此版本或安装位置需手动升级。");
                        body.push_str(if cfg!(windows) {
                            "退出 SkillDeck 后完整解压 ZIP，再运行新版。"
                        } else {
                            "打开 DMG，退出 SkillDeck 后将应用拖入「应用程序」。"
                        });
                    }
                } else if !can_install {
                    body.push_str("\n\n未找到唯一匹配的安装包，请到发布页查看。");
                }
            }
            State::Downloading(cancel, p) => {
                if cancel.load(Ordering::Relaxed) {
                    body.push_str("正在取消下载…");
                } else {
                    body.push_str(&p.message());
                    actions.push(button("取消下载", "app-cancel"));
                }
            }
            State::Staged(v, _) => {
                body.push_str(&format!("v{v} 已下载并通过校验。\n\n重启会关闭当前窗口并替换应用，保留技能、设置和使用记录。"));
                actions.push(choice("升级并重启", "app-install", -1, 2));
                actions.push(button("丢弃已下载的版本", "app-discard"));
            }
            State::Installing => body.push_str("正在准备重启，请不要关闭应用…"),
            State::Failed(message) => body.push_str(message),
        }
        if !self.updater.busy() {
            let label = match self.updater.state {
                State::Idle => "检查更新",
                State::Failed(_) => "重新检查",
                _ => "再次检查",
            };
            let style = if actions.is_empty() { 2 } else { 1 };
            actions.push(choice(label, "app-check", -1, style));
            actions.push(button("查看 GitHub 发布页", "app-page"));
            actions.push(button(
                if pref.auto {
                    "自动检查已开启  ·  点击关闭"
                } else {
                    "开启自动检查  ·  每天一次"
                },
                "app-auto",
            ));
        }
        if !self.updater.installing() {
            actions.push(button("返回设置", "settings"));
        }
        let height = match self.updater.state {
            State::Ready(Check::Available(_)) => 600.,
            State::Checking | State::Downloading(..) | State::Installing => 290.,
            State::Staged(..) => 350.,
            _ => 400.,
        };
        dialog(ui, TITLE, body, actions);
        ui.set_dialog_height(height);
        if let State::Downloading(_, Progress::Downloading(n)) = self.updater.state {
            ui.set_update_progress(n.into());
        }
    }

    fn check_update(&mut self, ui: &AppWindow, auto: bool) -> Result<()> {
        let t = now();
        let pref = &mut self.prefs.app_update;
        if self.updater.busy() || (auto && !pref.due(t)) {
            return Ok(());
        }
        if t < pref.retry_at {
            self.updater.state = State::Failed(RetryAt(pref.retry_at).to_string());
            return Ok(());
        }
        pref.attempted = Some(t);
        self.save()?;
        self.updater
            .run(ui, State::Checking, |_| Event::Checked(network::check()));
        Ok(())
    }

    fn update_event(&mut self, ui: &AppWindow) -> Result<()> {
        let Some(event) = self
            .updater
            .events
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        else {
            return Ok(());
        };
        let mut save = false;
        let next = match event {
            Event::Progress(progress) => {
                if let State::Downloading(cancel, p) = &mut self.updater.state {
                    *p = progress;
                    if ui.get_dialog() == TITLE && !cancel.load(Ordering::Relaxed) {
                        ui.set_update_progress(match progress {
                            Progress::Downloading(n) => n.into(),
                            _ => -1,
                        });
                        ui.set_body(
                            format!("当前版本   v{CURRENT}\n\n{}", progress.message()).into(),
                        );
                    }
                }
                return Ok(());
            }
            Event::Checked(Ok(check)) => {
                self.prefs.app_update.available = match &check {
                    Check::Available(o) => Some(o.version.clone()),
                    _ => None,
                };
                self.prefs.app_update.retry_at = 0;
                save = true;
                State::Ready(check)
            }
            Event::Staged(_) if matches!(&self.updater.state,State::Downloading(c,_) if c.load(Ordering::Relaxed)) => {
                State::Idle
            }
            Event::Staged(Ok((version, dir))) => State::Staged(version, dir),
            Event::Launched(Ok(())) => {
                slint::quit_event_loop()?;
                return Ok(());
            }
            Event::Checked(Err(err)) | Event::Staged(Err(err)) | Event::Launched(Err(err)) => {
                if let Some(retry) = err.downcast_ref::<RetryAt>() {
                    self.prefs.app_update.retry_at = retry.0;
                    save = true;
                }
                State::Failed(format!("{err:#}"))
            }
        };
        self.updater.events = None;
        self.updater.state = next;
        self.refresh_update_badge(ui);
        if ui.get_dialog() == TITLE {
            self.show_update(ui);
        }
        if save {
            self.save()?;
        }
        Ok(())
    }

    pub(crate) fn update_action(&mut self, ui: &AppWindow, cmd: &str) -> Result<()> {
        match cmd {
            "app-event" => return self.update_event(ui),
            "app-tick" => {
                if let Err(err) = self.check_update(ui, true) {
                    self.updater.state = State::Failed(err.to_string());
                }
                if ui.get_dialog() == TITLE {
                    self.show_update(ui);
                }
                return Ok(());
            }
            "app-open" => {
                if matches!(
                    self.updater.state,
                    State::Idle | State::Ready(Check::Current | Check::Ahead(_))
                ) {
                    self.check_update(ui, false)?;
                }
            }
            "app-check" => self.check_update(ui, false)?,
            "app-auto" => {
                self.prefs.app_update.auto = !self.prefs.app_update.auto;
                self.save()?;
                if self.prefs.app_update.auto {
                    self.check_update(ui, true)?;
                }
            }
            "app-page" => return Ok(webbrowser::open(PAGE)?),
            "app-download" => {
                let asset = self
                    .updater
                    .offer()?
                    .manual
                    .as_ref()
                    .context("当前平台没有适配包")?;
                return Ok(webbrowser::open(&asset.browser_download_url)?);
            }
            "app-stage" => {
                let offer = self.updater.offer()?.clone();
                let cancel = Arc::new(AtomicBool::new(false));
                self.updater.run(
                    ui,
                    State::Downloading(cancel.clone(), Progress::Preparing),
                    move |send| {
                        let result = network::stage(&offer, &cancel, |p| send(Event::Progress(p)));
                        Event::Staged(
                            result
                                .and_then(install::seal)
                                .map(|dir| (offer.version, dir)),
                        )
                    },
                );
            }
            "app-cancel" => {
                if let State::Downloading(cancel, _) = &self.updater.state {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            "app-discard" if matches!(self.updater.state, State::Staged(..)) => {
                self.updater.state = State::Idle
            }
            "app-install" if matches!(self.updater.state, State::Staged(..)) => {
                ensure!(!self.importing, "请等待统计导入完成，再重启升级。");
                if let State::Staged(version, dir) = std::mem::take(&mut self.updater.state) {
                    self.updater.run(ui, State::Installing, move |_| {
                        Event::Launched(install::launch(dir, &version))
                    });
                }
            }
            _ => return Ok(()),
        }
        self.refresh_update_badge(ui);
        self.show_update(ui);
        Ok(())
    }
}
