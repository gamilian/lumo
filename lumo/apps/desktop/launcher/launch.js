const element = (id) => document.getElementById(id);
function clearTicket() {
  element("ticket").hidden = true;
  element("ticket").textContent = "";
}
let expiry;
window.showTicket = (code) => {
  element("ticket").textContent = "仅交给可信管理员 · 120 秒有效\n" + code;
  element("ticket").hidden = false;
  clearTimeout(expiry);
  expiry = setTimeout(clearTicket, 120000);
};
window.renderHost = (title, detail, connected, managed) => {
  clearTicket();
  element("state").textContent = title;
  element("detail").textContent = detail;
  element("pair").hidden = !connected;
  element("shutdown").hidden = !managed;
  element("shutdown").open = false;
};
window.addEventListener("blur", clearTicket);
