// Acme demo shop: fictional client code, served on loopback by HEXE.
// The pages' Content-Security-Policy does not allow scripts, so a browser
// never runs this file; it is here so the recorded session has a script.
(function () {
  "use strict";

  var API = "/api/v1";

  function getJson(path) {
    return fetch(API + path, { credentials: "same-origin" }).then(function (r) {
      if (!r.ok) {
        throw new Error("request failed: " + r.status);
      }
      return r.json();
    });
  }

  function postJson(path, body) {
    return fetch(API + path, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body)
    }).then(function (r) {
      return r.json();
    });
  }

  function addToCart(sku, qty, coupon) {
    return postJson("/cart", { sku: sku, qty: qty, coupon: coupon });
  }

  function loadOrders(list) {
    return getJson("/orders").then(function (data) {
      list.textContent = "";
      data.orders.forEach(function (o) {
        var li = document.createElement("li");
        li.textContent = o.id + " · " + o.status + " · " + o.total;
        list.appendChild(li);
      });
    });
  }

  function wireButtons() {
    var buttons = document.querySelectorAll("[data-sku]");
    Array.prototype.forEach.call(buttons, function (b) {
      b.addEventListener("click", function () {
        addToCart(b.getAttribute("data-sku"), 1, "");
      });
    });
    var orders = document.getElementById("orders");
    if (orders) {
      loadOrders(orders);
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", wireButtons);
  } else {
    wireButtons();
  }
})();
