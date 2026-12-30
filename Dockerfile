# Một Dockerfile cho cả ba thành phần: docker build --target server|agent|probe .
# Tệp chạy được liên kết tĩnh (musl) nên dùng được trên mọi bản Linux x86_64.
FROM rust:1-alpine AS build
RUN apk add --no-cache build-base
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked --workspace \
 && mkdir -p /out /data && cp target/release/vmonitor-server target/release/vmonitor-agent target/release/vmonitor-probe /out/

# Chỉ chứa tệp chạy, dùng khi phát hành: docker build --target dist --output dist .
FROM scratch AS dist
COPY --from=build /out/ /

FROM gcr.io/distroless/static-debian12:nonroot AS probe
COPY --from=build /out/vmonitor-probe /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/vmonitor-probe"]

# Agent chạy bằng root để đọc được log hệ thống và thông tin mọi tiến trình.
FROM gcr.io/distroless/static-debian12 AS agent
COPY --from=build /out/vmonitor-agent /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/vmonitor-agent"]

FROM gcr.io/distroless/static-debian12:nonroot AS server
COPY --from=build /out/vmonitor-server /usr/local/bin/
EXPOSE 8080 4317
ENTRYPOINT ["/usr/local/bin/vmonitor-server"]
CMD ["serve"]
