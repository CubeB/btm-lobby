//! Changes made at once, and relays that send what nobody asked for. Stand-ins in this process,
//! so these run everywhere.

mod standin;

use std::time::Duration;

use lobby_core::mods::{ModDraft, PartSources};
use lobby_core::{Identity, LobbyClient};
use nostr::prelude::{Event, EventBuilder, FinalizeEvent, Keys, Kind as EventKind, Tag, Timestamp};
use standin::{Kind, Relay};

const SECOND: Duration = Duration::from_secs(1);

async fn client(urls: &[&str]) -> (LobbyClient, Identity) {
    let dir = tempfile::tempdir().unwrap();
    let me = Identity::load_or_create(dir.path()).unwrap();
    let urls: Vec<String> = urls.iter().map(|u| u.to_string()).collect();
    (LobbyClient::connect(&me, &urls).await.unwrap(), me)
}

#[tokio::test]
async fn follows_and_unfollows_made_at_once_all_count() {
    // long enough for the second to be asked for while the first waits
    let relay = Relay::start(Kind::Lag(SECOND / 5)).await;
    let (client, _) = client(&[&relay.url]).await;
    let [a, b, c] = [(); 3].map(|()| Keys::generate().public_key());
    client.follow(c).await.unwrap();
    let (one, two) = tokio::join!(client.follow(a), client.follow(b));
    one.unwrap();
    two.unwrap();
    let mut follows = client.follows().await.unwrap();
    follows.sort();
    let mut all = vec![a, b, c];
    all.sort();
    assert_eq!(follows, all);
    let (one, two) = tokio::join!(client.unfollow(a), client.unfollow(b));
    one.unwrap();
    two.unwrap();
    assert_eq!(client.follows().await.unwrap(), [c]);
}

#[tokio::test]
async fn what_wasnt_asked_for_neither_dates_a_mod_listing_nor_names_a_player() {
    let relay = Relay::start(Kind::Anything).await;
    let (client, identity) = client(&[&relay.url]).await;
    let me = client.public_key();
    let now = Timestamp::now().as_secs();
    let other = Keys::generate();
    let event = |kind, content: &str, at, by: &Keys| {
        EventBuilder::new(kind, content)
            .tags([Tag::identifier("keys")])
            .custom_created_at(Timestamp::from(at))
            .finalize(by)
            .unwrap()
    };
    // a relay can send any validly signed event to any question
    let far = now + 10 * 365 * 86400;
    relay.add(event(
        EventKind::TextNote,
        r#"{"name":"fake"}"#,
        far,
        &other,
    ));
    client
        .publish_mod(&ModDraft {
            mod_id: "keys".into(),
            digest: identity.public_key().to_hex().parse().unwrap(),
            size: 10,
            name: "Keys".into(),
            version: "1".into(),
            url: "https://mods.example/mod.json".parse().unwrap(),
            sources: PartSources::default(),
            description: "Keys for all".into(),
            readme: None,
            topics: Vec::new(),
        })
        .await
        .unwrap();
    for e in relay.events().iter().filter(|e| e.pubkey == me) {
        assert!(e.created_at.as_secs() < now + 60, "{}", e.created_at);
    }
    relay.add(event(
        EventKind::Metadata,
        r#"{"name":"real"}"#,
        now,
        &other,
    ));
    let found = client.profiles(&[other.public_key()]).await.unwrap();
    assert_eq!(found[&other.public_key()].name.as_deref(), Some("real"));

    // a note that looks like a list: of whom a player follows, and of Blossom servers
    let tagged = Keys::generate().public_key();
    let note = EventBuilder::new(EventKind::TextNote, "")
        .tags([
            Tag::public_key(tagged),
            Tag::custom("server", ["https://elsewhere.example"]),
        ])
        .custom_created_at(Timestamp::from(far))
        .finalize(&other)
        .unwrap();
    relay.add(note);
    let players = [other.public_key()];
    assert!(client.followed_by(&players).await.unwrap().is_empty());
    assert!(client.blossom_servers(&players).await.unwrap().is_empty());
}

/// A relay that sends all it has to every question: `wanted` events and one nobody asked for.
async fn full_of(wanted: impl Iterator<Item = Event>) -> Relay {
    let relay = Relay::start(Kind::Anything).await;
    for event in wanted {
        relay.add(event);
    }
    relay.add(
        EventBuilder::new(EventKind::TextNote, "stray")
            .finalize(&Keys::generate())
            .unwrap(),
    );
    relay
}

// A relay's limit counts what it sends, also what is then left out.
#[tokio::test]
async fn a_full_answer_with_a_stray_event_in_it_is_still_a_cut_one() {
    let followed = Keys::generate().public_key();
    let relay = full_of((0..99).map(|_| {
        EventBuilder::new(EventKind::ContactList, "")
            .tags([Tag::public_key(followed)])
            .finalize(&Keys::generate())
            .unwrap()
    }))
    .await;
    let (asking, _) = client(&[&relay.url]).await;
    assert!(asking.followers_of(followed).await.unwrap().more);
}
