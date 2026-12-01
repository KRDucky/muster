"use strict";

const byId = (id) => document.getElementById(id);
let token = null;
let editing = null;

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
  byId("audit").replaceChildren();
  byId("edit-panel").hidden = true;
  byId("create-panel").open = false;
  byId("create-form").reset();
  byId("edit-form").reset();
  editing = null;
  byId("message").textContent = message;
}

async function refresh() {
  const [overview, accounts, audit] = await Promise.all([
    request("/api/v1/admin/overview"),
    request("/api/v1/admin/users"),
    request("/api/v1/admin/audit"),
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
    const actions = document.createElement("td");
    const edit = document.createElement("button");
    edit.textContent = "Edit";
    edit.addEventListener("click", () => openEdit(account));
    const revoke = document.createElement("button");
    revoke.textContent = "Revoke sessions";
    revoke.addEventListener("click", () => {
      if (confirm("Sign out all sessions for " + account.username + "?")) {
        void mutate("/api/v1/admin/users/" + account.id + "/sessions/revoke", "POST");
      }
    });
    actions.className = "actions";
    actions.append(edit, revoke);
    row.append(actions);
    return row;
  });
  byId("accounts").replaceChildren(...rows);
  byId("audit").replaceChildren(...audit.map((entry) => {
    const row = document.createElement("tr");
    for (const value of [entry.created_at, entry.action, entry.actor_id, entry.target_id]) {
      const cell = document.createElement("td");
      cell.textContent = value;
      row.append(cell);
    }
    return row;
  }));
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

function openEdit(account) {
  editing = account.id;
  byId("edit-heading").textContent = "Edit " + account.username;
  byId("edit-name").value = account.display_name;
  byId("edit-email").value = account.email || "";
  byId("edit-status").value = account.status;
  byId("edit-status").disabled = account.is_instance_admin;
  byId("edit-panel").hidden = false;
  byId("edit-name").focus();
}

async function mutate(path, method, payload) {
  try {
    await request(path, {
      method,
      ...(payload === undefined ? {} : {
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      }),
    });
    await refresh();
    byId("message").textContent = "Changes saved.";
    return true;
  } catch (error) {
    if (error.status === 401) signedOut("Session expired or revoked.");
    else byId("message").textContent =
      error.status === 403 ? "Action forbidden. Administrator accounts cannot be suspended or disabled." :
      error.status === 409 ? "Username or email already exists." :
      error.status === 400 ? "Invalid account details or password." : "Unable to complete action. Refresh to check the current state.";
    return false;
  }
}

byId("create-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  const submit = form.querySelector("button");
  submit.disabled = true;
  const payload = {
    username: byId("new-username").value,
    display_name: byId("new-name").value,
    email: byId("new-email").value || null,
    password: byId("new-password").value,
  };
  byId("new-password").value = "";
  try {
    if (await mutate("/api/v1/admin/users", "POST", payload)) {
      form.reset();
      byId("create-panel").open = false;
    }
  } finally {
    submit.disabled = false;
  }
});

byId("edit-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!editing) return;
  const submit = event.currentTarget.querySelector("button");
  submit.disabled = true;
  try {
    if (await mutate("/api/v1/admin/users/" + editing, "PATCH", {
      display_name: byId("edit-name").value,
      email: byId("edit-email").value || null,
      status: byId("edit-status").value,
    })) {
      editing = null;
      byId("edit-panel").hidden = true;
    }
  } finally {
    submit.disabled = false;
  }
});

byId("cancel-edit").addEventListener("click", () => {
  editing = null;
  byId("edit-panel").hidden = true;
});
