"use strict";

const byId = (id) => document.getElementById(id);
let token = null;
let editing = null;
// Held only while the server asks for a second factor after a correct password.
let pendingLogin = null;
let tfaMode = null;
const cursors = { accounts: null, audit: null, invites: null };

function accountsPath() {
  const status = byId("status-filter").value;
  return "/api/v1/admin/users" + (status ? "?status=" + encodeURIComponent(status) : "");
}

async function request(path, options = {}) {
  const headers = new Headers(options.headers);
  if (token) headers.set("Authorization", "Bearer " + token);
  const response = await fetch(path, { ...options, headers, cache: "no-store", credentials: "omit" });
  if (!response.ok) {
    // Error bodies follow the API contract: { code, message, fields? }.
    const body = await response.json().catch(() => ({}));
    const error = new Error(body.message || "Request failed (" + response.status + ")");
    error.status = response.status;
    error.code = body.code;
    error.fields = body.fields;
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
  byId("invites").replaceChildren();
  cursors.accounts = cursors.audit = cursors.invites = null;
  byId("more-accounts").hidden = byId("more-audit").hidden = byId("more-invites").hidden = true;
  byId("invite-code").hidden = true;
  byId("invite-code").textContent = "";
  byId("invite-form").reset();
  byId("status-filter").value = "";
  pendingLogin = null;
  byId("login-credentials").hidden = false;
  byId("username").required = byId("password").required = true;
  byId("login-code-row").hidden = true;
  byId("login-code").required = false;
  byId("login-code").value = "";
  closeTfaForm();
  byId("tfa-codes").hidden = true;
  byId("tfa-codes").textContent = "";
  byId("edit-panel").hidden = true;
  byId("create-panel").open = false;
  byId("create-form").reset();
  byId("edit-form").reset();
  byId("reset-form").reset();
  editing = null;
  byId("message").textContent = message;
}

async function refresh() {
  const [overview, accounts, audit, registration, invites, twoFactor] = await Promise.all([
    request("/api/v1/admin/overview"),
    request(accountsPath()),
    request("/api/v1/admin/audit"),
    request("/api/v1/admin/registration"),
    request("/api/v1/admin/invites"),
    request("/api/v1/auth/2fa"),
  ]);
  showTfa(twoFactor);
  showInstance(await request("/api/v1/admin/instance"));
  byId("pending").textContent = overview.pendingAccounts;
  byId("policy").value = registration.policy;
  showInvites(invites, false);
  byId("identity").textContent = "Instance ID: " + overview.instanceId;
  byId("version").textContent = "Server version: " + overview.version;
  byId("count").textContent = overview.accounts;
  byId("active").textContent = overview.activeAccounts;
  byId("admins").textContent = overview.administrators;
  showAccounts(accounts, false);
  showAudit(audit, false);
}

function cells(row, values) {
  for (const value of values) {
    const cell = document.createElement("td");
    cell.textContent = value;
    row.append(cell);
  }
}

function showAccounts(page, append) {
  const rows = page.items.map((account) => {
    const row = document.createElement("tr");
    cells(row, [account.username, account.displayName, account.status,
      (account.isInstanceAdmin ? "Administrator" : "Member") + (account.twoFactorEnabled ? " · 2FA" : "")]);
    if (account.status === "pending" && account.applicationMessage) {
      const note = document.createElement("div");
      note.className = "application";
      note.textContent = account.applicationMessage;
      row.cells[0].append(note);
    }
    const actions = document.createElement("td");
    if (account.status === "pending") {
      const approve = document.createElement("button");
      approve.textContent = "Approve";
      approve.addEventListener("click", () => {
        void mutate("/api/v1/admin/users/" + account.id + "/approve", "POST");
      });
      const deny = document.createElement("button");
      deny.textContent = "Deny";
      deny.className = "danger";
      deny.addEventListener("click", () => {
        if (confirm("Deny " + account.username + "? Their account is disabled.")) {
          void mutate("/api/v1/admin/users/" + account.id + "/deny", "POST");
        }
      });
      actions.append(approve, deny);
    }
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
  if (append) byId("accounts").append(...rows);
  else byId("accounts").replaceChildren(...rows);
  cursors.accounts = page.nextCursor;
  byId("more-accounts").hidden = !page.nextCursor;
}

function showAudit(page, append) {
  const rows = page.items.map((entry) => {
    const row = document.createElement("tr");
    cells(row, [entry.createdAt, entry.action, entry.actorId, entry.targetId]);
    return row;
  });
  if (append) byId("audit").append(...rows);
  else byId("audit").replaceChildren(...rows);
  cursors.audit = page.nextCursor;
  byId("more-audit").hidden = !page.nextCursor;
}

function showInvites(page, append) {
  const rows = page.items.map((invite) => {
    const row = document.createElement("tr");
    const state = invite.revokedAt ? "Revoked" : invite.usable ? "Usable" : "Expired or used up";
    cells(row, [invite.createdAt, invite.note, invite.uses + " / " + invite.maxUses, invite.expiresAt, state]);
    const actions = document.createElement("td");
    if (!invite.revokedAt) {
      const revoke = document.createElement("button");
      revoke.textContent = "Revoke";
      revoke.addEventListener("click", () => {
        if (confirm("Revoke this invite? Accounts already created with it are not affected.")) {
          void mutate("/api/v1/admin/invites/" + invite.id, "DELETE");
        }
      });
      actions.append(revoke);
    }
    row.append(actions);
    return row;
  });
  if (append) byId("invites").append(...rows);
  else byId("invites").replaceChildren(...rows);
  cursors.invites = page.nextCursor;
  byId("more-invites").hidden = !page.nextCursor;
}

async function loadMore(list, path, show) {
  if (!cursors[list]) return;
  try {
    const separator = path.includes("?") ? "&" : "?";
    show(await request(path + separator + "cursor=" + encodeURIComponent(cursors[list])), true);
  } catch (error) {
    if (error.status === 401 || error.status === 403) signedOut("Session expired or access removed.");
    else byId("message").textContent = error.message;
  }
}

byId("more-accounts").addEventListener("click", () => loadMore("accounts", accountsPath(), showAccounts));
byId("more-invites").addEventListener("click", () => loadMore("invites", "/api/v1/admin/invites", showInvites));

byId("show-pending").addEventListener("click", () => {
  byId("status-filter").value = "pending";
  byId("status-filter").dispatchEvent(new Event("change"));
});

byId("status-filter").addEventListener("change", async () => {
  try {
    showAccounts(await request(accountsPath()), false);
  } catch (error) {
    if (error.status === 401 || error.status === 403) signedOut("Session expired or access removed.");
    else byId("message").textContent = error.message;
  }
});

byId("policy-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const submit = event.currentTarget.querySelector("button");
  submit.disabled = true;
  try {
    await mutate("/api/v1/admin/registration", "PUT", { policy: byId("policy").value });
  } finally {
    submit.disabled = false;
  }
});

byId("invite-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  const submit = form.querySelector("button");
  submit.disabled = true;
  try {
    const invite = await request("/api/v1/admin/invites", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        note: byId("invite-note").value,
        maxUses: Number(byId("invite-uses").value),
        expiresInHours: Number(byId("invite-hours").value),
      }),
    });
    byId("invite-code").textContent = "Invite code (shown only once, copy it now): " + invite.code;
    byId("invite-code").hidden = false;
    form.reset();
    byId("invite-panel").open = false;
    await refresh();
  } catch (error) {
    if (error.status === 401) signedOut("Session expired or revoked.");
    else byId("message").textContent = error.fields
      ? Object.entries(error.fields).map(([field, problem]) => field + ": " + problem).join("; ")
      : error.message;
  } finally {
    submit.disabled = false;
  }
});
byId("more-audit").addEventListener("click", () => loadMore("audit", "/api/v1/admin/audit", showAudit));

byId("login-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const submit = event.currentTarget.querySelector("button");
  submit.disabled = true;
  byId("message").textContent = "";
  const credentials = pendingLogin || { username: byId("username").value, password: byId("password").value };
  byId("password").value = "";
  try {
    const code = byId("login-code").value.trim();
    const body = JSON.stringify({ ...credentials, twoFactorCode: pendingLogin && code ? code : null });
    byId("login-code").value = "";
    const result = await request("/api/v1/auth/login", {
      method: "POST", headers: { "Content-Type": "application/json" }, body,
    });
    pendingLogin = null;
    byId("login-credentials").hidden = false;
    byId("username").required = byId("password").required = true;
    byId("login-code-row").hidden = true;
    byId("login-code").required = false;
    token = result.accessToken;
    await refresh();
    byId("login").hidden = true;
    byId("dashboard").hidden = false;
    byId("logout").hidden = false;
  } catch (error) {
    if (!token && (error.code === "second_factor_required" || (pendingLogin && error.code === "invalid_second_factor"))) {
      // Correct password: ask for the code without asking for the password again.
      pendingLogin = credentials;
      byId("login-credentials").hidden = true;
      byId("username").required = byId("password").required = false;
      byId("login-code-row").hidden = false;
      byId("login-code").required = true;
      byId("login-code").focus();
      byId("message").textContent = error.message;
      return;
    }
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
  byId("edit-name").value = account.displayName;
  byId("edit-email").value = account.email || "";
  byId("edit-status").value = account.status;
  byId("reset-2fa").hidden = account.isInstanceAdmin || !account.twoFactorEnabled;
  byId("edit-application").textContent = account.applicationMessage === null || account.applicationMessage === undefined
    ? "" : "Application message: " + (account.applicationMessage || "(none)");
  byId("edit-application").hidden = account.applicationMessage === null || account.applicationMessage === undefined;
  byId("edit-status").disabled = account.isInstanceAdmin || account.status === "pending"; // pending: Approve or Deny
  byId("reset-form").hidden = account.isInstanceAdmin;
  byId("reset-form").reset();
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
    else byId("message").textContent = error.fields
      ? Object.entries(error.fields).map(([field, problem]) => field + ": " + problem).join("; ")
      : error.code && error.status < 500 ? error.message
      : "Unable to complete action. Refresh to check the current state.";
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
    displayName: byId("new-name").value,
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
      displayName: byId("edit-name").value,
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

byId("reset-2fa").addEventListener("click", async () => {
  if (!editing || !confirm("Remove two-factor authentication from this account and sign out all of its sessions?")) return;
  if (await mutate("/api/v1/admin/users/" + editing + "/2fa/reset", "POST")) {
    editing = null;
    byId("edit-panel").hidden = true;
  }
});

function showInstance(settings) {
  byId("instance-name").value = settings.name;
  byId("instance-description").value = settings.description;
  byId("instance-accent").value = settings.accentColor || "";
  byId("instance-language").value = settings.language;
  byId("instance-tags").value = settings.tags.join(", ");
  byId("instance-listing").checked = settings.publicListing;
  byId("instance-members").checked = settings.showMemberCount;
}

byId("instance-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const submit = event.currentTarget.querySelector("button[type=submit]");
  submit.disabled = true;
  try {
    await mutate("/api/v1/admin/instance", "PUT", {
      name: byId("instance-name").value,
      description: byId("instance-description").value,
      accentColor: byId("instance-accent").value.trim() || null,
      language: byId("instance-language").value,
      tags: byId("instance-tags").value.split(",").map((tag) => tag.trim()).filter(Boolean),
      publicListing: byId("instance-listing").checked,
      showMemberCount: byId("instance-members").checked,
    });
  } finally {
    submit.disabled = false;
  }
});

function showTfa(status) {
  byId("tfa-status").textContent = status.totpEnabled
    ? "On. " + status.recoveryCodesRemaining + " unused recovery codes."
    : "Off. Turn it on to protect this administrator account.";
  byId("tfa-start").hidden = status.totpEnabled;
  byId("tfa-regenerate").hidden = byId("tfa-disable").hidden = !status.totpEnabled;
}

function openTfaForm(mode) {
  tfaMode = mode;
  byId("tfa-form").hidden = false;
  byId("tfa-password").focus();
}

function closeTfaForm() {
  tfaMode = null;
  byId("tfa-form").hidden = true;
  byId("tfa-form").reset();
  byId("tfa-setup").hidden = true;
  byId("tfa-secret").textContent = byId("tfa-uri").textContent = "";
}

function showRecoveryCodes(codes) {
  byId("tfa-codes").textContent =
    "Recovery codes (shown only once; store them somewhere safe, each works once):\n" + codes.join("\n");
  byId("tfa-codes").hidden = false;
}

byId("tfa-start").addEventListener("click", async () => {
  try {
    const setup = await request("/api/v1/auth/2fa/totp/setup", { method: "POST" });
    byId("tfa-secret").textContent = setup.secret;
    byId("tfa-uri").textContent = setup.otpauthUri;
    byId("tfa-setup").hidden = false;
    openTfaForm("enable");
  } catch (error) {
    byId("message").textContent = error.message;
  }
});
byId("tfa-regenerate").addEventListener("click", () => openTfaForm("regenerate"));
byId("tfa-disable").addEventListener("click", () => openTfaForm("disable"));
byId("tfa-cancel").addEventListener("click", closeTfaForm);

byId("tfa-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const path = { enable: "/api/v1/auth/2fa/totp/enable", regenerate: "/api/v1/auth/2fa/recovery-codes",
    disable: "/api/v1/auth/2fa/disable" }[tfaMode];
  if (!path) return;
  const submit = event.currentTarget.querySelector("button[type=submit]");
  submit.disabled = true;
  const payload = { currentPassword: byId("tfa-password").value, code: byId("tfa-code").value };
  byId("tfa-password").value = byId("tfa-code").value = "";
  try {
    const result = await request(path, {
      method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(payload),
    });
    closeTfaForm();
    if (result && result.recoveryCodes) showRecoveryCodes(result.recoveryCodes);
    else byId("tfa-codes").hidden = true;
    await refresh();
    byId("message").textContent = "Changes saved.";
  } catch (error) {
    if (error.status === 401) signedOut("Session expired or revoked.");
    else byId("message").textContent = error.fields
      ? Object.entries(error.fields).map(([field, problem]) => field + ": " + problem).join("; ")
      : error.message;
  } finally {
    submit.disabled = false;
  }
});

byId("reset-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!editing) return;
  const form = event.currentTarget;
  const submit = form.querySelector("button");
  const password = byId("reset-password").value;
  byId("reset-password").value = "";
  if (!confirm("Set a new password and sign out every session of this account?")) return;
  submit.disabled = true;
  try {
    await mutate("/api/v1/admin/users/" + editing + "/password", "POST", { password });
  } finally {
    submit.disabled = false;
  }
});

byId("cancel-edit").addEventListener("click", () => {
  editing = null;
  byId("edit-panel").hidden = true;
});
