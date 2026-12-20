const host = "browser_bridge";

const send = (message) => browser.runtime.sendNativeMessage(host, message);

const call = async (message) => {
  try {
    return (await send(message)) || { error: "no reply from native host" };
  } catch (e) {
    return { error: e.message };
  }
};

const activeTabUrl = async () => {
  const [tab] = await browser.tabs.query({
    active: true,
    currentWindow: true,
  });
  return tab.url;
};

const element = (tag, text) => {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
};

const sessionLink = (session) => {
  const link = element("a", session.name);
  link.href = session.dashboard;
  link.addEventListener("click", async (event) => {
    event.preventDefault();
    await browser.tabs.create({ url: session.dashboard });
    window.close();
  });
  return link;
};

const sessionItem = (session) => {
  const item = document.createElement("li");
  item.append(sessionLink(session));
  if (session.status) {
    item.append(element("span", ` (${session.status})`));
  }
  if (session.title) {
    const title = element("span", session.title);
    title.className = "detail";
    item.append(title);
  }
  return item;
};

const render = (reply) => {
  const container = document.getElementById("sessions");
  if (reply.error) {
    container.replaceChildren(element("p", reply.error));
  } else if (reply.sessions.length === 0) {
    container.replaceChildren(element("p", "No jw session on this PR/MR"));
  } else {
    const list = document.createElement("ul");
    list.append(...reply.sessions.map(sessionItem));
    container.replaceChildren(list);
  }
};

const main = async () => {
  const url = await activeTabUrl();
  document.getElementById("review").addEventListener("click", async () => {
    const reply = await call({ action: "review", url });
    if (reply.error) {
      render(reply);
    } else {
      window.close();
    }
  });
  render(await call({ action: "status", url }));
};

main();
