/**
 * Focus Reminder - Frontend Logic & Tauri IPC Bridge
 * Adheres strictly to Apple HIG principles and keyboard navigation
 */

(function () {
  'use strict';

  // DOM Elements
  const overlayContainer = document.getElementById('overlayContainer');
  const reminderCard = document.getElementById('reminderCard');
  const reminderTitle = document.getElementById('reminderTitle');
  const reminderTime = document.getElementById('reminderTime');
  const reminderLocation = document.getElementById('reminderLocation');
  const locationRow = document.getElementById('locationRow');
  const calendarName = document.getElementById('calendarName');
  const calendarDot = document.getElementById('calendarDot');
  const btnDismiss = document.getElementById('btnDismiss');
  const btnDismissLabel = btnDismiss.querySelector('.btn-label');
  const btnSnooze = document.getElementById('btnSnooze');

  let currentReminderId = null;

  /**
   * Safe Tauri invoke helper
   */
  async function invokeTauri(cmd, args = {}) {
    if (window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke) {
      try {
        return await window.__TAURI__.core.invoke(cmd, args);
      } catch (err) {
        console.error(`Tauri command '${cmd}' error:`, err);
        return null;
      }
    } else {
      console.log(`[Browser/Dev Mode] Simulated Tauri invoke '${cmd}':`, args);
      return null;
    }
  }

  /**
   * Display Reminder in Apple HIG Card
   */
  function showReminder(eventData) {
    if (!eventData) return;

    currentReminderId = eventData.id || null;
    reminderTitle.textContent = eventData.summary || 'Recordatorio de Tarea';
    reminderTime.textContent = eventData.formatted_time || 'Ahora mismo';

    if (eventData.calendar_name) {
      calendarName.textContent = eventData.calendar_name;
    }
    if (eventData.color) {
      calendarDot.style.backgroundColor = eventData.color;
      calendarDot.style.boxShadow = `0 0 6px ${eventData.color}`;
    }

    if (btnDismissLabel) {
      btnDismissLabel.textContent =
        eventData.source === 'notion' ? 'Completar en Notion' : 'Descartar / Completar';
    }

    if (eventData.location && eventData.location.trim().length > 0) {
      reminderLocation.textContent = eventData.location;
      locationRow.style.display = 'flex';
    } else {
      locationRow.style.display = 'none';
    }

    // Activate modal with Apple ease animation
    overlayContainer.classList.add('is-active');

    // Focus primary button for immediate keyboard action
    setTimeout(() => {
      btnDismiss.focus();
    }, 100);
  }

  /**
   * Hide Reminder modal
   */
  function hideReminder() {
    overlayContainer.classList.remove('is-active');
  }

  /**
   * Action: Dismiss / Complete
   */
  async function handleDismiss() {
    hideReminder();
    await invokeTauri('dismiss_reminder', { id: currentReminderId });
  }

  /**
   * Action: Snooze 10 minutes
   */
  async function handleSnooze(minutes = 10) {
    hideReminder();
    await invokeTauri('snooze_reminder', {
      id: currentReminderId,
      minutes: minutes
    });
  }

  // Event Listeners for UI Buttons
  btnDismiss.addEventListener('click', handleDismiss);
  btnSnooze.addEventListener('click', () => handleSnooze(10));

  // Keyboard navigation per Apple HIG
  window.addEventListener('keydown', (e) => {
    if (!overlayContainer.classList.contains('is-active')) return;

    if (e.key === 'Escape') {
      e.preventDefault();
      handleSnooze(10);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      handleDismiss();
    }
  });

  // Listen for Rust Tauri events
  async function setupTauriListeners() {
    if (window.__TAURI__ && window.__TAURI__.event && window.__TAURI__.event.listen) {
      await window.__TAURI__.event.listen('reminder-trigger', (event) => {
        showReminder(event.payload);
      });
      await window.__TAURI__.event.listen('hide-reminder', () => {
        hideReminder();
      });
    }
  }

  // Initialize
  document.addEventListener('DOMContentLoaded', () => {
    setupTauriListeners();

    // Dev/Preview Mode trigger helper (for standalone browser testing)
    window.__showPreviewReminder = function (sampleData) {
      showReminder(sampleData || {
        id: 'sample-event-1',
        summary: 'Reunión de Planificación de Proyecto',
        formatted_time: '16:30 – 17:30',
        calendar_name: 'Google Calendar (Trabajo)',
        location: 'Google Meet / meet.google.com/xyz',
        color: '#0a84ff'
      });
    };

    // If running in development outside Tauri, show preview after 600ms
    if (!window.__TAURI__) {
      setTimeout(() => {
        window.__showPreviewReminder();
      }, 400);
    }
  });
})();
