//! Built-in commands and the glue between the input box and
//! [`CommandController`].
//!
//! Ported from `controllers/commands/CommandController.cpp`. Each group of
//! built-ins lives in its own file, like `controllers/commands/builtin/**`
//! in C++; add a file and register its commands in [`register_builtins`].

mod channel;
mod chat_settings;
mod misc;
mod moderation;
mod participation;
pub(super) mod pin;
mod reply;
mod technorino;
mod twitch;

use std::path::PathBuf;

use chatterino_core::commands::{CommandController, CommandEnv, CommandsFile};
use chatterino_core::layout::SplitId;

use super::ChatterinoApp;

/// What a built-in gets, like the C++ `CommandContext`.
pub struct CommandContext {
    /// The typed words, the command name first.
    pub words: Vec<String>,
    /// The channel the command was typed in.
    pub channel: String,
    /// The split whose input box it was typed in.
    pub split: SplitId,
}

/// A built-in command. Returns text to send as a chat message, usually
/// empty.
pub type Builtin = fn(&mut ChatterinoApp, &CommandContext) -> String;

pub type Commands = CommandController<Builtin>;

/// `TWITCH_WHISPER_COMMANDS`.
const TWITCH_WHISPER_COMMANDS: [&str; 2] = ["/w", ".w"];

/// Registers the built-in commands, in the order of the C++ constructor
/// (that order is also the tab completion order).
pub fn register_builtins(commands: &mut Commands) {
    // Deprecated commands.
    commands.register("/ignore", twitch::ignore_user);
    commands.register("/unignore", twitch::unignore_user);
    commands.register("/follow", misc::follow);
    commands.register("/unfollow", misc::unfollow);

    // Supported commands.
    commands.register("/uptime", misc::uptime);
    commands.register("/block", twitch::block_user);
    commands.register("/unblock", twitch::unblock_user);
    commands.register("/user", misc::user);
    commands.register("/usercard", misc::open_usercard);
    commands.register("/requests", misc::requests);
    commands.register("/lowtrust", misc::lowtrust);
    commands.register("/logs", technorino::open_logs);
    commands.register("/chatters", twitch::chatters);
    commands.register("/mods", technorino::get_moderators);
    commands.register("/clip", channel::clip);
    commands.register("/marker", channel::marker);
    commands.register("/popout", misc::popout);
    commands.register("/popup", misc::popup);
    commands.register("/streamlink", misc::streamlink);
    commands.register("/clearmessages", misc::clearmessages);
    commands.register("/settitle", channel::set_title);
    commands.register("/setgame", channel::set_game);
    commands.register("/openurl", misc::open_url);
    commands.register("/raw", misc::send_raw_message);
    #[cfg(debug_assertions)]
    commands.register("/fakemsg", misc::inject_fake_message);
    commands.register("/reply", reply::send_reply);
    commands.register("/copy", misc::copy_to_clipboard);
    commands.register("/color", twitch::update_user_color);
    commands.register("/clear", moderation::delete_all_messages);
    commands.register("/delete", moderation::delete_one_message);
    commands.register("/mod", moderation::add_moderator);
    commands.register("/unmod", moderation::remove_moderator);
    commands.register("/announce", channel::announce);
    commands.register("/announceblue", channel::announce_blue);
    commands.register("/announcegreen", channel::announce_green);
    commands.register("/announceorange", channel::announce_orange);
    commands.register("/announcepurple", channel::announce_purple);
    commands.register("/vip", moderation::add_vip);
    commands.register("/unvip", moderation::remove_vip);
    commands.register("/founders", technorino::get_founders);
    commands.register("/unban", moderation::unban_user);
    commands.register("/untimeout", moderation::unban_user);
    commands.register("/raid", channel::start_raid);
    commands.register("/unraid", channel::cancel_raid);
    commands.register("/emoteonly", chat_settings::emote_only);
    commands.register("/emoteonlyoff", chat_settings::emote_only_off);
    commands.register("/subscribers", chat_settings::subscribers);
    commands.register("/subscribersoff", chat_settings::subscribers_off);
    commands.register("/slow", chat_settings::slow);
    commands.register("/slowoff", chat_settings::slow_off);
    commands.register("/followers", chat_settings::followers);
    commands.register("/followersoff", chat_settings::followers_off);
    commands.register("/uniquechat", chat_settings::unique_chat);
    commands.register("/r9kbeta", chat_settings::unique_chat);
    commands.register("/uniquechatoff", chat_settings::unique_chat_off);
    commands.register("/r9kbetaoff", chat_settings::unique_chat_off);
    commands.register("/timeout", moderation::send_timeout);
    commands.register("/ban", moderation::send_ban);
    commands.register("/banid", moderation::send_ban_by_id);
    commands.register("/warn", moderation::send_warn);
    commands.register("/monitor", moderation::monitor_user);
    commands.register("/restrict", moderation::restrict_user);
    commands.register("/unmonitor", moderation::unmonitor_user);
    commands.register("/unrestrict", moderation::unrestrict_user);
    for name in TWITCH_WHISPER_COMMANDS {
        commands.register(name, twitch::send_whisper);
    }
    commands.register("/vips", technorino::get_vips);
    commands.register("/commercial", channel::start_commercial);
    commands.register("/shield", moderation::shield_mode_on);
    commands.register("/shieldoff", moderation::shield_mode_off);
    commands.register("/shoutout", channel::send_shoutout);
    commands.register("/poll", participation::create_poll);
    commands.register("/cancelpoll", participation::cancel_poll);
    commands.register("/endpoll", participation::end_poll_command);
    commands.register("/prediction", participation::create_prediction);
    commands.register("/lockprediction", participation::lock_prediction);
    commands.register("/cancelprediction", participation::cancel_prediction);
    commands.register("/completeprediction", participation::complete_prediction);
    commands.register("/pin", pin::pin);
    commands.register("/unpin", pin::unpin);
}

/// Builds the command controller with the built-ins and the user's custom
/// commands from `commands.json`.
pub fn load() -> Commands {
    let mut commands = Commands::default();
    register_builtins(&mut commands);
    if let Some(path) = commands_path()
        && let Ok(text) = std::fs::read_to_string(&path)
    {
        match serde_json::from_str::<CommandsFile>(&text) {
            Ok(file) => commands.set_custom_commands(file.commands),
            Err(err) => tracing::warn!("could not read {}: {err}", path.display()),
        }
    }
    commands
}

/// `CommandController::save`: writes the custom commands to
/// `commands.json`.
pub fn save(commands: &Commands) {
    let Some(path) = commands_path() else {
        return;
    };
    let file = CommandsFile {
        commands: commands.custom_commands().to_vec(),
    };
    let json = match serde_json::to_string_pretty(&file) {
        Ok(json) => json,
        Err(err) => {
            tracing::warn!("could not serialize the commands: {err}");
            return;
        }
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::read_to_string(&path).is_ok_and(|old| old == json) {
        // `SaveMethod::OnlySaveIfChanged`
        return;
    }
    if let Err(err) = std::fs::write(&path, json) {
        tracing::warn!("could not write {}: {err}", path.display());
    }
}

/// Where `commands.json` lives: next to `settings.json`, like
/// `Paths::settingsDirectory`. The file has the C++ format, so a
/// `commands.json` copied from Chatterino works as is.
fn settings_dir() -> Option<PathBuf> {
    super::settings_dir()
}

fn commands_path() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("commands.json"))
}

/// The commands tab completion offers: custom, then built-in, then
/// Twitch's (`CommandSource::initializeItems`).
pub fn completion_items(commands: &Commands) -> Vec<chatterino_core::completion::CommandItem> {
    chatterino_core::completion::command_items(
        commands.custom_commands().iter().map(|c| c.name.as_str()),
        commands.builtin_names().iter().map(String::as_str),
    )
}

impl ChatterinoApp {
    /// The values custom command `{variables}` refer to.
    pub(super) fn command_env(&self, channel_name: &str) -> CommandEnv {
        let channel = self.session.state.channel(channel_name);
        CommandEnv {
            channel_name: channel_name.to_owned(),
            channel_id: channel.and_then(|c| c.room_state.room_id.clone()),
            // Filled in once live status is tracked.
            stream_game: None,
            stream_title: None,
            my_id: self
                .session
                .account
                .as_ref()
                .map(|a| a.user_id.clone())
                .unwrap_or_default(),
            my_name: self
                .session
                .account
                .as_ref()
                .map(|a| a.login.clone())
                .unwrap_or_default(),
            message: None,
        }
    }

    /// Adds a system message to a channel (`Channel::addSystemMessage`).
    pub(super) fn add_system_message(&mut self, channel: &str, text: &str) {
        if let Some(channel) = self.session.state.channel_mut(channel) {
            channel.push(chatterino_core::Message::system(text));
        }
    }
}
