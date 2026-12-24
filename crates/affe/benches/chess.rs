//! Benchmarks of the chess engine of the easter egg (Task 23): the speed of the sunfish port in
//! nodes per second. The search is deterministic, so a fixed depth visits a fixed number of nodes
//! and the throughput printed by criterion is nodes/s.
//!
//! * `chess_search/start_depth_5`: the starting position.
//! * `chess_search/kiwipete_depth_4`: a position with many captures, pins and castling.
//! * `chess_movegen/legal_moves_kiwipete`: the legal moves of the UI's validation.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};

use affe::eggs::sunfish::{Budget, Position, Searcher};

fn search(c: &mut Criterion) {
    let mut group = c.benchmark_group("chess_search");
    group.sample_size(10);
    let kiwipete =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    for (name, pos, depth) in [
        ("start_depth_5", Position::initial(), 5),
        ("kiwipete_depth_4", kiwipete, 4),
    ] {
        let nodes = Searcher::new()
            .think(&pos, &[pos], &Budget::depth(depth), None)
            .nodes;
        group.throughput(Throughput::Elements(nodes));
        group.bench_function(name, |b| {
            b.iter(|| Searcher::new().think(&pos, &[pos], &Budget::depth(depth), None))
        });
    }
    group.finish();

    let mut group = c.benchmark_group("chess_movegen");
    let pos = kiwipete;
    group.bench_function("legal_moves_kiwipete", |b| b.iter(|| pos.legal_moves()));
    group.finish();
}

criterion_group!(benches, search);
criterion_main!(benches);
