# Build from the repository root:
#   docker build -f crates/hexe-oracle/deploy/Dockerfile -t hexe-oracle .
# Run: see docs/ORACLE.md ("Or in Docker").
FROM rust:1.88-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p hexe-oracle

FROM debian:bookworm-slim
RUN useradd --system --uid 10053 --home /var/lib/hexe-oracle --shell /usr/sbin/nologin hexe-oracle \
 && install -d -m 0700 -o hexe-oracle /var/lib/hexe-oracle
COPY --from=build /src/target/release/hexe-oracle /usr/local/bin/hexe-oracle
USER hexe-oracle
VOLUME ["/var/lib/hexe-oracle"]
EXPOSE 53/udp 53/tcp 80 443 25 465
# Ports below 1024 as a non-root user: Docker 20.10+ sets
# net.ipv4.ip_unprivileged_port_start=0 in the container by default; on an
# older engine pass --sysctl net.ipv4.ip_unprivileged_port_start=0.
ENTRYPOINT ["/usr/local/bin/hexe-oracle"]
CMD ["--config", "/etc/hexe-oracle/config.toml"]
