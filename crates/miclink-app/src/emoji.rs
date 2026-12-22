//! The emoji offered for a sound, each with the words it is found by.

const ALL: &str = "
📣 megaphone announce shout cheer|📢 loudspeaker speaker|🔊 volume loud sound|🔔 bell ding notification|🚨 siren alarm police|📯 horn airhorn air-horn|🎺 trumpet fanfare|🥁 drum drums badum rimshot|🎸 guitar riff|🎹 piano keys|🎻 violin sad|🎷 sax saxophone jazz|🎤 mic microphone sing voice|🎧 headphones|🎵 music song note|🎶 melody notes|📻 radio|🎬 movie clap action scene|🎮 game controller gaming|🕹 joystick arcade retro
😂 laugh laughing lol haha|🤣 rofl laughter|😆 giggle|😁 grin smile|😎 cool sunglasses|😍 love heart eyes|🥰 cute adore|😘 kiss|🤔 think thinking hmm|🤨 suspicious sus eyebrow|😏 smirk|😐 neutral bruh|😬 awkward cringe|🙄 eyeroll|😴 sleep snore|🤯 mind blown|😱 scream scared horror|😨 fear jumpscare|😭 cry crying|😢 sad tear|😡 angry rage mad|🤬 swear censor beep bleep|🥳 party birthday|🤡 clown honk circus|🤖 robot|👻 ghost boo spooky|💀 skull dead death|👽 alien|😈 devil evil|🤠 cowboy yeehaw western|🥶 cold freeze|🥵 hot|🤮 vomit puke|🤧 sneeze sick|🥱 yawn bored|🤫 shh quiet silence|🫡 salute|🤓 nerd actually|😇 angel holy|🧐 monocle
👏 clap applause clapping|👍 yes thumbs like good correct|👎 no thumbs dislike bad|👋 hello hi bye wave|🙏 please thanks pray|💪 strong muscle|👊 punch hit|🤝 deal handshake|🖕 finger|👌 ok nice perfect|✌ peace victory|🤞 luck fingers|🫶 hands heart|👀 eyes look|🧠 brain smart|👑 king queen crown|🕺 dance disco|💃 dancer latin|🏃 run running
🔥 fire lit burn|💥 boom explosion explode bang|⚡ lightning zap electric thunder|✨ sparkle magic wow|⭐ star|🌟 shine level up levelup|💫 dizzy|🎉 tada celebrate confetti win|🎊 confetti ball|🏆 trophy winner champion|🥇 medal gold first|🎯 target bullseye|💯 hundred perfect|❤ heart|💔 heartbreak broken|💣 bomb|🔫 gun shot pew|⚔ sword fight battle|🛡 shield|🚀 rocket launch|💸 money cash|💰 coin coins bag cash|💎 gem diamond|🪙 coin mario|🎁 gift present|❓ question what huh|❗ alert warning exclamation|❌ wrong error fail buzzer|✅ right correct check success|⛔ stop|⏰ clock alarm time|⏱ timer countdown|⌛ wait waiting elevator|📞 phone call ring|📱 mobile message text|💻 computer windows startup|📸 camera photo shutter|🔑 key unlock|🔨 hammer build|🚪 door knock|💡 idea light|🧨 firecracker
🐶 dog bark woof|🐱 cat meow|🐸 frog|🐔 chicken cluck|🐓 rooster morning|🐄 cow moo|🐑 sheep|🐐 goat|🐷 pig oink|🐴 horse|🐒 monkey|🦆 duck quack|🦅 eagle|🐺 wolf howl|🦁 lion roar|🐻 bear|🐍 snake hiss|🦗 cricket crickets silence|🐝 bee buzz|🐟 fish|🦖 dinosaur rex|🦄 unicorn
🌧 rain|⛈ storm thunder|🌊 waves sea ocean water|💨 wind fart whoosh|❄ snow christmas|☀ sun morning|🌙 night moon|🌈 rainbow|🍕 pizza|🍔 burger|🍟 fries|🍿 popcorn|🍺 beer cheers|🍾 champagne pop|☕ coffee|🥤 drink soda slurp|🍌 banana|🍆 aubergine|💩 poop|🚽 toilet flush|🚗 car engine vroom|🚓 police|🚑 ambulance|🚂 train|✈ plane|🏁 race finish|⚽ football goal soccer|🏀 basketball|🥊 boxing round|🎲 dice|🎰 slot jackpot casino|🔮 magic crystal|🎭 drama theatre|🏠 home|🎄 christmas|🎃 halloween|🇮🇹 italy italian|🏴‍☠️ pirate";

pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> { ALL.split(['|', '\n']).filter_map(|e| e.trim().split_once(' ')) }

/// The emoji that fits the name of a sound best: the one with the longest matching word.
pub fn for_name(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    // longer words may also be part of a word ("airhorn2", "laughing")
    all().filter_map(|(e, tags)| tags.split(' ').filter(|t| words.contains(t) || t.len() > 4 && name.contains(t)).map(|t| t.len()).max().map(|n| (n, e)))
        .fold((0, "📣"), |best, x| if x.0 > best.0 { x } else { best }).1
}

/// What the search box finds. An emoji typed or pasted there is offered as it is.
pub fn search(q: &str) -> Vec<String> {
    let q = q.trim().to_lowercase();
    if !q.is_empty() && !q.chars().any(|c| c.is_alphanumeric()) && q.chars().any(|c| c as u32 > 0x2000) { return vec![q]; }
    all().filter(|(_, tags)| q.is_empty() || tags.contains(&q)).map(|(e, _)| e.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_get_a_fitting_emoji() {
        assert_eq!(for_name("air-horn"), "📯");
        assert_eq!(for_name("Sad Violin (short)"), "🎻");
        assert_eq!(for_name("vine boom 2"), "💥");
        assert_eq!(for_name("luminewave-endless-xyz"), "📣");
        assert_eq!(search("goat"), ["🐐"]);
        assert_eq!(search("🫠"), ["🫠"]);
        let mut seen = std::collections::HashSet::new();
        assert!(all().count() > 150 && all().all(|(e, t)| !e.is_ascii() && !t.is_empty() && seen.insert(e)), "each once");
    }
}
