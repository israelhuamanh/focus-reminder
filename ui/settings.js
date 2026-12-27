/**
 * Focus Reminder — End-User Visual Settings Controller (1-Click Browser OAuth)
 */

(function () {
  'use strict';

  const isTauri = Boolean(window.__TAURI__ && window.__TAURI__.core);

  const feedbackBanner = document.getElementById('feedbackBanner');
  const footerSummary = document.getElementById('footerSummary');
  const btnSyncNow = document.getElementById('btnSyncNow');
  const btnSaveSettings = document.getElementById('btnSaveSettings');

  // Google Elements
  const googleEnabled = document.getElementById('googleEnabled');
  const googleBody = document.getElementById('googleBody');
  const googleStatusPill = document.getElementById('googleStatusPill');
  const btnConnectGoogle = document.getElementById('btnConnectGoogle');
  const btnDisconnectGoogle = document.getElementById('btnDisconnectGoogle');
  const btnPreviewGoogle = document.getElementById('btnPreviewGoogle');

  // Notion Elements
  const notionEnabled = document.getElementById('notionEnabled');
  const notionBody = document.getElementById('notionBody');
  const notionStatusPill = document.getElementById('notionStatusPill');
  const btnConnectNotionOAuth = document.getElementById('btnConnectNotionOAuth');
  const btnFetchNotionDbs = document.getElementById('btnFetchNotionDbs');
  const notionDbSelect = document.getElementById('notionDbSelect');
  const notionMarkDone = document.getElementById('notionMarkDone');
  const btnPreviewNotion = document.getElementById('btnPreviewNotion');

  // Internal state preserved invisibly for the user
  let cachedSettings = {};
  let selectedDatabaseId = '';
  let selectedDatabaseName = '';
  let detectedTitleProp = 'Name';
  let detectedDateProp = 'Date';
  let detectedStatusProp = '';
  let detectedStatusType = '';
  let detectedDoneValue = 'Done';

  async function invoke(cmd, args = {}) {
    if (isTauri) {
      return await window.__TAURI__.core.invoke(cmd, args);
    }
    return simulateBrowserDemo(cmd);
  }

  function showFeedback(message, type = 'info') {
    feedbackBanner.hidden = false;
    feedbackBanner.textContent = message;
    feedbackBanner.className = 'feedback-banner';
    if (type === 'success') feedbackBanner.classList.add('is-success');
    if (type === 'error') feedbackBanner.classList.add('is-error');
  }

  function updateSectionStates() {
    googleBody.classList.toggle('is-disabled', !googleEnabled.checked);
    notionBody.classList.toggle('is-disabled', !notionEnabled.checked);
  }

  function updateStatusPills(googleConnected, notionConnected) {
    if (googleConnected) {
      googleStatusPill.textContent = 'Conectado';
      googleStatusPill.classList.add('is-connected');
      btnConnectGoogle.textContent = 'Cambiar cuenta de Google';
      btnDisconnectGoogle.hidden = false;
    } else {
      googleStatusPill.textContent = 'Sin conectar';
      googleStatusPill.classList.remove('is-connected');
      btnConnectGoogle.textContent = 'Continuar con Google en el navegador';
      btnDisconnectGoogle.hidden = true;
    }

    if (notionConnected) {
      notionStatusPill.textContent = selectedDatabaseName
        ? `Conectado • ${selectedDatabaseName}`
        : 'Conectado';
      notionStatusPill.classList.add('is-connected');
      btnConnectNotionOAuth.textContent = 'Reconectar Notion';
    } else {
      notionStatusPill.textContent = 'Sin conectar';
      notionStatusPill.classList.remove('is-connected');
      btnConnectNotionOAuth.textContent = 'Continuar con Notion en el navegador';
    }
  }

  function applySchemaSilently(schema) {
    selectedDatabaseId = schema.id;
    selectedDatabaseName = schema.title || 'Notion';
    const props = schema.properties || [];

    const titleProp = props.find((p) => p.prop_type === 'title');
    const dateProp = props.find((p) => p.prop_type === 'date');
    const statusProp = props.find((p) => p.prop_type === 'status' || p.prop_type === 'checkbox');

    if (titleProp) detectedTitleProp = titleProp.name;
    if (dateProp) detectedDateProp = dateProp.name;
    if (statusProp) {
      detectedStatusProp = statusProp.name;
      detectedStatusType = statusProp.prop_type;
      if (statusProp.suggested_done_value) {
        detectedDoneValue = statusProp.suggested_done_value;
      }
    }

    notionEnabled.checked = true;
    updateSectionStates();
    updateStatusPills(googleStatusPill.classList.contains('is-connected'), true);
  }

  function buildSettingsPayload() {
    return {
      ...cachedSettings,
      google_enabled: googleEnabled.checked,
      notion_enabled: notionEnabled.checked,
      notion_database_id: selectedDatabaseId || notionDbSelect.value.trim(),
      notion_database_name: selectedDatabaseName,
      notion_title_property: detectedTitleProp,
      notion_date_property: detectedDateProp,
      notion_status_property: detectedStatusProp,
      notion_status_type: detectedStatusType,
      notion_done_value: detectedDoneValue,
      notion_mark_done_on_dismiss: notionMarkDone.checked
    };
  }

  async function refreshNotionDatabases() {
    const token = cachedSettings.notion_token || '';
    if (!token) {
      showFeedback('Primero pulsa «Continuar con Notion en el navegador» para vincular tu cuenta.', 'info');
      return;
    }

    btnFetchNotionDbs.disabled = true;
    btnFetchNotionDbs.textContent = 'Actualizando…';
    try {
      const dbs = await invoke('list_notion_databases', { token });
      notionDbSelect.innerHTML = '';

      if (!dbs || dbs.length === 0) {
        const opt = document.createElement('option');
        opt.value = '';
        opt.textContent = '— No compartiste ninguna página o calendario al iniciar sesión —';
        notionDbSelect.appendChild(opt);
      } else {
        for (const db of dbs) {
          const opt = document.createElement('option');
          opt.value = db.id;
          opt.textContent = db.title;
          notionDbSelect.appendChild(opt);
        }

        const targetId = selectedDatabaseId || dbs[0].id;
        notionDbSelect.value = targetId;
        const schema = await invoke('inspect_notion_database', {
          token,
          databaseInput: targetId
        });
        applySchemaSilently(schema);
        showFeedback(`Calendario «${schema.title}» listo para sincronizar.`, 'success');
      }
    } catch (err) {
      showFeedback(String(err), 'error');
    } finally {
      btnFetchNotionDbs.disabled = false;
      btnFetchNotionDbs.textContent = 'Actualizar lista';
    }
  }

  async function loadInitialStatus() {
    try {
      const status = await invoke('get_connection_status');
      const s = status.settings || {};
      cachedSettings = s;

      googleEnabled.checked = s.google_enabled !== false;
      notionEnabled.checked = Boolean(s.notion_enabled);
      selectedDatabaseId = s.notion_database_id || '';
      selectedDatabaseName = s.notion_database_name || '';
      detectedTitleProp = s.notion_title_property || 'Name';
      detectedDateProp = s.notion_date_property || 'Date';
      detectedStatusProp = s.notion_status_property || '';
      detectedStatusType = s.notion_status_type || '';
      detectedDoneValue = s.notion_done_value || 'Done';
      notionMarkDone.checked = s.notion_mark_done_on_dismiss !== false;

      if (selectedDatabaseId) {
        notionDbSelect.innerHTML = '';
        const opt = document.createElement('option');
        opt.value = selectedDatabaseId;
        opt.textContent = selectedDatabaseName || selectedDatabaseId;
        opt.selected = true;
        notionDbSelect.appendChild(opt);
      }

      updateSectionStates();
      updateStatusPills(status.google_connected, status.notion_connected);
    } catch (err) {
      showFeedback(`No se pudo cargar la configuración: ${err}`, 'error');
    }
  }

  googleEnabled.addEventListener('change', updateSectionStates);
  notionEnabled.addEventListener('change', updateSectionStates);

  btnConnectGoogle.addEventListener('click', async () => {
    try {
      const msg = await invoke('connect_google', { clientId: null, clientSecret: null });
      showFeedback(msg || 'Completa el inicio de sesión en tu navegador.', 'success');
    } catch (err) {
      showFeedback(String(err), 'error');
    }
  });

  btnDisconnectGoogle.addEventListener('click', async () => {
    try {
      await invoke('disconnect_google');
      updateStatusPills(false, notionStatusPill.classList.contains('is-connected'));
      showFeedback('Cuenta de Google Calendar desconectada.', 'info');
    } catch (err) {
      showFeedback(String(err), 'error');
    }
  });

  btnConnectNotionOAuth.addEventListener('click', async () => {
    try {
      const msg = await invoke('connect_notion_oauth', { clientId: null, clientSecret: null });
      showFeedback(msg || 'Autoriza el acceso a tu calendario en el navegador.', 'success');
    } catch (err) {
      showFeedback(String(err), 'error');
    }
  });

  btnFetchNotionDbs.addEventListener('click', refreshNotionDatabases);

  notionDbSelect.addEventListener('change', async () => {
    const dbId = notionDbSelect.value;
    const token = cachedSettings.notion_token || '';
    if (!dbId || !token) return;
    try {
      const schema = await invoke('inspect_notion_database', { token, databaseInput: dbId });
      applySchemaSilently(schema);
      showFeedback(`Plantilla «${schema.title}» seleccionada.`, 'success');
    } catch (err) {
      showFeedback(String(err), 'error');
    }
  });

  btnPreviewGoogle.addEventListener('click', () => invoke('test_trigger', { source: 'google' }));
  btnPreviewNotion.addEventListener('click', () => invoke('test_trigger', { source: 'notion' }));

  btnSyncNow.addEventListener('click', async () => {
    btnSyncNow.disabled = true;
    btnSyncNow.textContent = 'Sincronizando…';
    try {
      const report = await invoke('sync_calendar');
      reportSyncResult('Sincronización completada', report);
    } catch (err) {
      showFeedback(String(err), 'error');
    } finally {
      btnSyncNow.disabled = false;
      btnSyncNow.textContent = 'Sincronizar Ahora';
    }
  });

  btnSaveSettings.addEventListener('click', async () => {
    btnSaveSettings.disabled = true;
    btnSaveSettings.textContent = 'Guardando…';
    try {
      const report = await invoke('save_app_settings', { newSettings: buildSettingsPayload() });
      reportSyncResult('Configuración guardada', report);
      await loadInitialStatus();
    } catch (err) {
      showFeedback(String(err), 'error');
    } finally {
      btnSaveSettings.disabled = false;
      btnSaveSettings.textContent = 'Guardar Cambios';
    }
  });

  function reportSyncResult(prefix, report) {
    if (!report) return;
    if (report.errors && report.errors.length > 0) {
      showFeedback(`${prefix} con avisos: ${report.errors.join(' | ')}`, 'error');
    } else {
      showFeedback(
        `${prefix}: ${report.google_events} eventos de Google Calendar · ${report.notion_events} tareas de Notion.`,
        'success'
      );
      footerSummary.textContent = `Última sincronización: ${report.total_events} recordatorios activos`;
    }
  }

  if (window.__TAURI__ && window.__TAURI__.event) {
    window.__TAURI__.event.listen('connections-updated', async (evt) => {
      await loadInitialStatus();
      if (evt.payload === 'google') {
        showFeedback('Google Calendar conectado correctamente.', 'success');
      } else if (evt.payload === 'notion') {
        await refreshNotionDatabases();
      }
    });
  }

  function simulateBrowserDemo(cmd) {
    if (cmd === 'get_connection_status') {
      return Promise.resolve({
        google_connected: false,
        notion_connected: false,
        settings: {
          google_enabled: true,
          notion_enabled: true,
          notion_mark_done_on_dismiss: true
        }
      });
    }
    if (cmd === 'save_app_settings' || cmd === 'sync_calendar') {
      return Promise.resolve({ total_events: 2, google_events: 1, notion_events: 1, errors: [] });
    }
    return Promise.resolve('Modo demostración en navegador.');
  }

  document.addEventListener('DOMContentLoaded', loadInitialStatus);
})();
