#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

use std::sync::Arc;
use std::time::Duration;

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Error, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const ARTICLE: usize = 16 * 1024;

fn corpus() -> Corpus {
    Corpus::generate(93, 32, ARTICLE)
}

fn endpoint(port: u16, tls: TlsMode) -> Endpoint {
    Endpoint::new("127.0.0.1", port, tls, None, Duration::from_secs(5)).unwrap()
}

fn provider(endpoint: Endpoint, connections: usize, depth: usize, priority: u32) -> Provider {
    let config = PoolConfig {
        max_connections: connections,
        pipeline_depth: depth,
        idle_timeout: Duration::from_secs(60),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Downloads::new(connections * depth)).unwrap(),
        key: format!("p{priority}"),
        name: format!("p{priority}"),
        priority,
        backbone: None,
    }
}

fn read(client: &Arc<Client>, id: &str, workload: Workload) -> JoinHandle<Result<(), Error>> {
    let (client, id) = (Arc::clone(client), id.to_owned());
    tokio::spawn(async move { client.body(&id, workload, None).await.map(drop) })
}

#[tokio::test]
async fn a_second_command_goes_out_while_the_first_body_is_being_read() {
    let corpus = corpus();
    let (first, second) = (corpus.articles[0].clone(), corpus.articles[1].clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (a, b) = (first.clone(), second.clone());
    let provider_side = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"200 ready\r\n").await.unwrap();
        assert!(
            lines
                .next_line()
                .await
                .unwrap()
                .unwrap()
                .contains(&a.message_id)
        );
        let (head, tail) = a.wire.split_at(a.wire.len() / 2);
        let reply = format!("222 0 <{}> body\r\n", a.message_id);
        write.write_all(reply.as_bytes()).await.unwrap();
        write.write_all(head).await.unwrap();
        let next = timeout(Duration::from_secs(1), lines.next_line())
            .await
            .expect("the second command waited for the first body to finish")
            .unwrap()
            .unwrap();
        assert!(next.contains(&b.message_id));
        write.write_all(tail).await.unwrap();
        let reply = format!("222 0 <{}> body\r\n", b.message_id);
        write.write_all(reply.as_bytes()).await.unwrap();
        write.write_all(&b.wire).await.unwrap();
        let _ = lines.next_line().await;
    });
    let client = Arc::new(Client::new([provider(
        endpoint(port, TlsMode::Plain),
        1,
        4,
        0,
    )]));
    let head = read(&client, &first.message_id, Workload::Stream);
    sleep(Duration::from_millis(60)).await;
    let behind = client.body(&second.message_id, Workload::Stream, None);
    let body = timeout(Duration::from_secs(3), behind)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body.data.len(), ARTICLE);
    head.await.unwrap().unwrap();
    drop(client);
    provider_side.await.unwrap();
}

#[tokio::test]
async fn pipelined_requests_over_tls_stay_in_order_when_written_mid_body() {
    let corpus = corpus();
    let server = LoopbackServer::start_tls(corpus.articles.clone())
        .await
        .unwrap();
    let endpoint = endpoint(server.addr().port(), TlsMode::Unverified);
    let client = Arc::new(Client::new([provider(endpoint, 1, 4, 0)]));
    let reads: Vec<_> = corpus.articles[..24]
        .iter()
        .map(|article| {
            let (client, id) = (Arc::clone(&client), article.message_id.clone());
            tokio::spawn(async move {
                let body = client.body(&id, Workload::Stream, None).await.unwrap();
                assert_eq!(body.data.len(), ARTICLE);
            })
        })
        .collect();
    for read in reads {
        read.await.unwrap();
    }
}
