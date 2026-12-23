# Контекст сборки: корень репозитория (docker build -f addon/Dockerfile .). Сборка идёт в CI, на Pi только pull готового образа.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY bot ./bot
COPY examples/luck ./examples/luck
COPY examples/ha-bridge ./examples/ha-bridge
COPY examples/linked-roles ./examples/linked-roles
RUN cd bot && cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/bot/target/release/main-bot /usr/local/bin/main-bot
# Настройки читаются из /data/options.json самим ботом, в окружение секреты не попадают.
CMD ["main-bot"]
