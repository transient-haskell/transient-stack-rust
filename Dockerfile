# syntax=docker/dockerfile:1
# Native examples of transient-core, built in release mode, plus the generic web client.
FROM rust:1.91-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p transient-core --examples \
    && mkdir /out \
    && find target/release/examples -maxdepth 1 -type f -perm -u+x ! -name '*.so' ! -name '*.d' -exec cp {} /out/ \;

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /usr/local/bin/
WORKDIR /app
# The nodes serve ./static/index.html of the working directory (generic client of the Transient stack).
ADD https://github.com/transient-haskell/transient-stack.git#master:static /app/static
EXPOSE 8080
CMD ["hello_web", "--start", "0.0.0.0:8080"]
