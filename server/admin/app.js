"use strict";

const byId = (id) => document.getElementById(id);
let token = null;

async function request(path, options = {}) {
  const headers = new Headers(options.headers);
  if (token) headers.set("Authorization", "Bearer " + token);
  const response = await fetch(path, { ...options, headers, cache: "no-store", credentials: "omit" });
  if (!response.ok) {
    const error = new Error("Request failed (" + response.status + ")");
    error.status = response.status;
    throw error;
  }
  return response.status === 204 ? null : response.json();
}

function signedOut(message = "") {
  token = null;
  byId("login").hidden = false;
  byId("dashboard").hidden = true;
  byId("logout").hidden = true;
  byId("accounts").replaceChildren();
  byId("message").textContent = message;
}

async function refresh() {
  const [overview, accounts] = await Promise.all([
    request("/api/v1/admin/overview"),
    request("/api/v1/admin/users"),
  ]);
  byId("identity").textContent = "Instance ID: " + overview.instance_id;
  byId("version").textContent = "Server version: " + overview.version;
  byId("count").textContent = overview.accounts;
  byId("active").textContent = overview.active_accounts;
  byId("admins").textContent = overview.administrators;
  const rows = accounts.map((account) => {
    const row = document.createElement("tr");
    for (const value of [account.username, account.display_name, account.status, account.is_instance_admin ? "Administrator" : "Member"]) {
      const cell = document.createElement("td");
      cell.textContent = value;
      row.append(cell);
    }
    return row;
  });
  byId("accounts").replaceChildren(...rows);
}

byId("login-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const submit = event.currentTarget.querySelector("button");
  submit.disabled = true;
  byId("message").textContent = "";
  try {
    const body = JSON.stringify({ username: byId("username").value, password: byId("password").value });
    byId("password").value = "";
    const result = await request("/api/v1/auth/login", {
      method: "POST", headers: { "Content-Type": "application/json" }, body,
    });
    token = result.access_token;
    await refresh();
    byId("login").hidden = true;
    byId("dashboard").hidden = false;
    byId("logout").hidden = false;
  } catch (error) {
    if (token) {
      try { await request("/api/v1/auth/logout", { method: "POST" }); } catch { /* Session may already be invalid. */ }
    }
    signedOut(error.status === 403 ? "Administrator access required." :
      error.status === 401 ? "Invalid credentials or expired session." :
      error.status === 429 ? "Too many attempts. Try again in a minute." : "Unable to sign in.");
  } finally {
    submit.disabled = false;
  }
});

byId("refresh").addEventListener("click", async () => {
  try {
    await refresh();
    byId("message").textContent = "";
  } catch (error) {
    if (error.status === 401 || error.status === 403) signedOut("Session expired or access removed.");
    else byId("message").textContent = "Unable to refresh accounts.";
  }
});

byId("logout").addEventListener("click", async () => {
  try {
    await request("/api/v1/auth/logout", { method: "POST" });
    signedOut();
  } catch {
    signedOut("Signed out locally. Server-side session revocation could not be confirmed.");
  }
});
