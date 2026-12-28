# Se construye desde la raíz del repositorio: docker build -f apps/server/Dockerfile -t lumbra-server .
FROM rust:1.95-alpine AS build
RUN apk add --no-cache musl-dev gcc
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lumbra-server

FROM alpine:3.22
RUN adduser -D -H -u 10001 lumbra && mkdir -p /datos/copias && chown -R lumbra /datos
COPY --from=build /src/target/release/lumbra-server /usr/local/bin/
USER lumbra
VOLUME /datos
ENV LUMBRA_DB=/datos/lumbra.db LUMBRA_COPIAS=/datos/copias
EXPOSE 8080
HEALTHCHECK --interval=60s CMD wget -qO- http://127.0.0.1:8080/salud || exit 1
CMD ["lumbra-server"]
