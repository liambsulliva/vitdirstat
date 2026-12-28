export const startCopyButtons = () => {
  document.querySelectorAll<HTMLElement>("[data-code]").forEach((block) => {
    block.querySelector("[data-copy]")?.addEventListener("click", async () => {
      await navigator.clipboard.writeText(block.dataset.code ?? "");
      block.dataset.copied = "";
      setTimeout(() => delete block.dataset.copied, 1000);
    });
  });
};
