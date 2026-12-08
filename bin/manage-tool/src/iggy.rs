//! `iggy`: the stream and the main topics. wakuwaku creates only the
//! `retry_<topic>` topics, when a consumer starts.

use crate::modules;
use crate::settings;
use anyhow::Context;
use clap::Subcommand;
use wakuwaku::deps::iggy::prelude::{
    Identifier, IggyClient, StreamClient, StreamCreateOptions, TopicClient, TopicCreateOptions,
};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    iggy: settings::Iggy,
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Create the stream and every module's topics that do not exist yet.
    /// Existing topics are left as they are.
    Provision,
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    let client = args.iggy.connect().await?;
    match args.action {
        Action::Provision => provision(&client, &args.iggy.iggy_stream).await,
    }
}

async fn provision(client: &IggyClient, stream: &str) -> anyhow::Result<()> {
    let stream_id = Identifier::named(stream).context("parsing IGGY_STREAM")?;
    let existing = client
        .get_stream(&stream_id)
        .await
        .with_context(|| format!("reading Iggy stream {stream}"))?;
    if existing.is_none() {
        client
            .create_stream(stream, &StreamCreateOptions::default())
            .await
            .with_context(|| format!("creating Iggy stream {stream}"))?;
        println!("stream {stream}: created");
    } else {
        println!("stream {stream}: exists");
    }

    for topic in modules::topics() {
        let name = topic.name;
        let topic_id =
            Identifier::named(name).with_context(|| format!("parsing topic name {name}"))?;
        let existing = client
            .get_topic(&stream_id, &topic_id)
            .await
            .with_context(|| format!("reading Iggy topic {stream}/{name}"))?;
        match existing {
            None => {
                let options = TopicCreateOptions {
                    partitions_count: Some(topic.partitions),
                    ..TopicCreateOptions::default()
                };
                client
                    .create_topic(&stream_id, name, &options)
                    .await
                    .with_context(|| format!("creating Iggy topic {stream}/{name}"))?;
                println!(
                    "topic {stream}/{name}: created with {} partitions",
                    topic.partitions
                );
            }
            Some(details) if details.partitions_count == topic.partitions => {
                println!("topic {stream}/{name}: exists");
            }
            // Repartitioning would move existing keys to other partitions;
            // leave that to the operator.
            Some(details) => eprintln!(
                "warning: topic {stream}/{name} has {} partitions, but its module declares {}; \
                 left unchanged",
                details.partitions_count, topic.partitions
            ),
        }
    }
    Ok(())
}
