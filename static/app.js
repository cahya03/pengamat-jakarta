(function () {
  function getCsrfToken() {
    var meta = document.querySelector('meta[name="csrf-token"]');
    if (meta && meta.content) return meta.content;
    var match = document.cookie.match(/(?:^|;\s*)csrf_token=([^;]+)/);
    return match ? decodeURIComponent(match[1]) : "";
  }

  document.addEventListener("htmx:configRequest", function (evt) {
    var tok = getCsrfToken();
    if (tok) {
      evt.detail.headers["X-CSRF-Token"] = tok;
    }
  });

  window.showToast = function (msg) {
    var el = document.createElement("div");
    el.className = "toast";
    el.textContent = msg;
    document.body.appendChild(el);
    setTimeout(function () {
      el.remove();
    }, 3500);
  };

  window.apiFetch = async function (url, options) {
    var opts = options || {};
    opts.headers = opts.headers || {};
    var tok = getCsrfToken();
    if (tok) {
      opts.headers["X-CSRF-Token"] = tok;
    }
    if (opts.json !== undefined) {
      opts.headers["Content-Type"] = "application/json";
      opts.body = JSON.stringify(opts.json);
      delete opts.json;
    }
    var resp = await fetch(url, opts);
    if (resp.status === 401 && !opts._retried && url !== "/auth/login" && url !== "/auth/refresh") {
      try {
        var refResp = await fetch("/auth/refresh", { method: "POST" });
        if (refResp.ok) {
          var refJson = await refResp.json();
          if (refJson && refJson.csrf_token) {
            var meta = document.querySelector('meta[name="csrf-token"]');
            if (meta) meta.content = refJson.csrf_token;
            opts.headers["X-CSRF-Token"] = refJson.csrf_token;
          }
          opts._retried = true;
          resp = await fetch(url, opts);
        }
      } catch (_) {}
    }
    var isJson = (resp.headers.get("content-type") || "").includes("application/json");
    var payload = isJson ? await resp.json() : await resp.text();
    if (!resp.ok) {
      var errMsg = (payload && payload.error) ? payload.error : ("Gagal (" + resp.status + ")");
      throw new Error(errMsg);
    }
    return payload;
  };

  // Refresh token proaktif setiap 45 menit agar sesi tidak putus saat input Laphar
  if (document.querySelector('meta[name="csrf-token"]')) {
    setInterval(async function () {
      try {
        var r = await fetch("/auth/refresh", { method: "POST" });
        if (r.ok) {
          var j = await r.json();
          var m = document.querySelector('meta[name="csrf-token"]');
          if (m && j && j.csrf_token) m.content = j.csrf_token;
        }
      } catch (_) {}
    }, 45 * 60 * 1000);
  }

  window.logoutApp = async function () {
    await fetch("/auth/logout", { method: "POST" });
    window.location.href = "/login";
  };

  // Hubungkan banner SSE Early Warning pada halaman terautentikasi
  document.addEventListener("DOMContentLoaded", function () {
    var banner = document.getElementById("sse-alert-banner");
    var bannerText = document.getElementById("sse-alert-text");
    if (!banner || !bannerText || typeof EventSource === "undefined") return;

    try {
      var es = new EventSource("/api/peringatan/stream");
      es.addEventListener("peringatan", function (ev) {
        try {
          var data = JSON.parse(ev.data);
          bannerText.textContent =
            "[" + data.level + " | Skor " + data.skor + "] " + data.judul + " (" + data.tanggal + ")";
          banner.style.display = "flex";
        } catch (_) {}
      });
    } catch (_) {}
  });
})();
