# LiveKit with Muster's patch (see README.md): server subscriptions bypass
# canSubscribe, which Muster's voice routing needs.
#
#   docker build -t muster-livekit:v1.9.11 deploy/livekit
FROM golang:1.25-alpine AS builder

ARG LIVEKIT_VERSION=v1.9.11
ARG TARGETARCH

RUN apk add --no-cache git
WORKDIR /workspace
RUN git clone --depth 1 --branch "$LIVEKIT_VERSION" https://github.com/livekit/livekit.git .
COPY 0001-server-subscriptions-bypass-cansubscribe.patch /tmp/
RUN git apply /tmp/0001-server-subscriptions-bypass-cansubscribe.patch
RUN go mod download
RUN CGO_ENABLED=0 GOOS=linux GOARCH=$TARGETARCH go build -trimpath -o livekit-server ./cmd/server

FROM alpine
COPY --from=builder /workspace/livekit-server /livekit-server
ENTRYPOINT ["/livekit-server"]
