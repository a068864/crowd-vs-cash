export default function (pi) {
  pi.on("before_provider_request", (event) => {
    const payload = event && event.payload;
    if (!payload || typeof payload !== "object") {
      return;
    }
    const tempRaw = process.env.CVC_PI_TEMPERATURE;
    if (tempRaw !== undefined && tempRaw !== "") {
      const temp = Number(tempRaw);
      if (Number.isFinite(temp)) {
        payload.temperature = temp;
      }
    }
    const maxTokRaw = process.env.CVC_PI_MAX_TOKENS;
    if (maxTokRaw !== undefined && maxTokRaw !== "") {
      const maxTok = Number.parseInt(maxTokRaw, 10);
      if (Number.isFinite(maxTok) && maxTok > 0) {
        if ("max_completion_tokens" in payload) {
          payload.max_completion_tokens = Math.max(Number(payload.max_completion_tokens || 0), maxTok);
        } else {
          payload.max_tokens = Math.max(Number(payload.max_tokens || 0), maxTok);
        }
      }
    }
    return payload;
  });
}
