<!--
  The Lumen wordmark, inline so its curves are drawn at the screen's own pixels.
  The shapes are those of `lumen-logo.svg` and `lumen-icon-small.svg`.
-->
<script lang="ts">
  /** `compact` is the square mark, for where the wordmark does not fit. */
  let { compact = false }: { compact?: boolean } = $props();

  const id = $props.id();
  const gradient = `brand-${id}`;
</script>

{#if compact}
  <svg
    class="brand-mark"
    role="img"
    aria-label="Lumen"
    viewBox="0 0 1024 1024"
    width="32"
    height="32"
    shape-rendering="geometricPrecision"
  >
    <linearGradient id={gradient} gradientUnits="userSpaceOnUse" x1="192" y1="0" x2="768" y2="0">
      <stop offset="0" stop-color="#894dfa" />
      <stop offset="0.22" stop-color="#c04dd2" />
      <stop offset="0.44" stop-color="#fa5292" />
      <stop offset="0.69" stop-color="#fb8369" />
      <stop offset="1" stop-color="#f8984f" />
    </linearGradient>
    <rect width="1024" height="1024" rx="224" fill="#121214" />
    <g fill="url(#{gradient})">
      <path d="M192 192H320V832H192Z" />
      <path d="M384 384H512V704H640V384H768V768L704 832H448L384 768Z" />
    </g>
  </svg>
{:else}
  <svg
    class="brand-logo"
    role="img"
    aria-label="Lumen"
    viewBox="303 307 1398 465"
    width="120"
    height="40"
    shape-rendering="geometricPrecision"
  >
    <linearGradient id={gradient} gradientUnits="userSpaceOnUse" x1="353" y1="0" x2="1651" y2="0">
      <stop offset="0" stop-color="#894dfa" />
      <stop offset="0.22" stop-color="#c04dd2" />
      <stop offset="0.44" stop-color="#fa5292" />
      <stop offset="0.69" stop-color="#fb8369" />
      <stop offset="1" stop-color="#f8984f" />
    </linearGradient>
    <g fill="url(#{gradient})">
      <path d="M353 365q0-8 8-8H416q8 0 8 8V708q0 8-8 8H361q-8 0-8-8Z" />
      <path d="M464 477q0-8 8-8H527q8 0 8 8V612C535 640 553 657 578 657S621 640 621 612V477q0-8 8-8H684q8 0 8 8V610C692 678 644 722 578 722S464 678 464 610Z" />
      <path d="M730 573C730 507 776 463 843 463C867 463 892 477.5 906.5 492Q920.5 506 934.5 492C949 477.5 974 463 998 463C1063 463 1111 507 1111 573V708q0 8-8 8H1048q-8 0-8-8V573C1040 545 1023 528 998 528S956 545 956 573V708q0 8-8 8H893q-8 0-8-8V573C885 545 868 528 843 528S801 545 801 573V708q0 8-8 8H738q-8 0-8-8Z" />
      <path fill-rule="evenodd" d="M1388 614H1213C1219 641 1242 658 1272 658C1290 658 1305 652 1316 643Q1321.5 638.5 1328 643.5L1366 672.5Q1372 677 1367 682.7C1347 705.5 1312 722 1270 722C1194 722 1141 667 1141 592.5S1195 463 1270 463S1397 519 1397 594Q1397 601 1396 607Q1395 614 1388 614ZM1213 570H1326C1321 542 1298 524 1269 524S1218 542 1213 570Z" />
      <path d="M1423 573C1423 507 1471 463 1537 463S1651 507 1651 573V708q0 8-8 8H1588q-8 0-8-8V573C1580 545 1562 528 1537 528S1494 545 1494 573V708q0 8-8 8H1431q-8 0-8-8Z" />
    </g>
  </svg>
{/if}
