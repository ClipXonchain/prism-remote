# Prism connection server (rendezvous + encrypted relay).
#   docker build -f deploy/Dockerfile -t prism-server .
#   docker run -d --name prism-server --restart unless-stopped \
#     -p 47801:47801/udp -v prism-data:/data prism-server
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p prism-server

FROM debian:bookworm-slim
COPY --from=build /src/target/release/prism-server /usr/local/bin/prism-server
VOLUME /data
EXPOSE 47801/udp
ENTRYPOINT ["prism-server", "--listen", "0.0.0.0:47801", "--data", "/data"]
