const title = "Review in nvim";

browser.pageAction.onClicked.addListener(async (tab) => {
  let failure = null;
  try {
    const reply = await browser.runtime.sendNativeMessage("browser_bridge", {
      action: "review",
      url: tab.url,
    });
    if (reply && reply.error) {
      failure = reply.error;
    }
  } catch (e) {
    failure = e.message;
  }
  if (failure) {
    console.error(`${title}: ${failure}`);
  }
  browser.pageAction.setTitle({
    tabId: tab.id,
    title: failure ? `${title}: ${failure}` : title,
  });
});
