# Wallet & Payments

Your renzora.com wallet holds money you've added and money you've earned. You top it up with a card, spend it on marketplace assets, and withdraw what you earn from your own sales.

> **Prices are in US dollars.** renzora.com shows every price and balance in dollars. Behind the scenes amounts are stored as credits, where **1 credit = $0.10** (10 credits = $1.00). The **r1-alpha8 editor still shows credits**: its store, wallet and upload panels show a $1.00 asset as **10 credits**, and a $25.00 balance as **250 credits**.

## Your wallet

Everything to do with money lives on the [Wallet page](/wallet). It shows three numbers at the top:

| Stat | Meaning |
|---|---|
| **Balance** | Money available to spend right now |
| **Earnings** | Money earned from your sales and referrals, available to withdraw |
| **Total Spent** | What you've spent buying assets |

Below that you can add funds, see your referral link, and browse your full transaction history. Your balance is also shown in the site header next to your profile.

## Adding funds

Payments go through **Stripe Checkout**. From the [Wallet page](/wallet), pick one of the quick amounts or enter your own, then you're redirected to Stripe to pay securely by card.

| Amount | Tag |
|---|---|
| $5 | |
| $10 | |
| $25 | Popular |
| $50 | Best Value |

There are no bulk bonuses: $10 adds exactly $10 to your balance. For any other amount, use the custom field (**minimum $5**, in whole dollars).

> Funds are added to your balance automatically once Stripe confirms the payment. If you cancel at the Stripe screen, nothing is charged.

## Buying assets

To buy an asset:

1. Open an asset on the [Marketplace](/marketplace).
2. Click **Buy for $X**. The price is paid from your balance.
3. The asset is added to your [Library](/library).

A few rules the purchase flow enforces:

- **Free assets** are simply added to your Library at no cost.
- You **can't buy the same asset twice**. Once it's in your Library, it's yours.
- Buying your **own** asset just grants you access; you're never charged for it.
- If your balance is too low, the purchase is rejected. Add funds first.

## Earning as a creator

When someone buys your asset, the sale is split between you and the platform:

- **You keep 80%** of the sale price.
- **Renzora takes a 20% platform fee** (hosting, bandwidth, and payment processing).

> Example: you list an asset for **$50.00**. Each sale earns you **$40.00** and the platform fee is **$10.00**.

Sales and referral rewards go to your **Earnings**. From there you can withdraw them to your bank (below), or press **Move to balance** on the Wallet page to spend them on the marketplace. Money moved into your balance can no longer be withdrawn.

### Withdrawing to your bank

Payouts go through **Stripe Connect**:

1. In [Settings](/settings), connect a bank account and complete Stripe onboarding (a one-time Stripe Express setup).
2. In [Settings](/settings), request a withdrawal from your earnings.
3. The amount is deducted from your earnings and a Stripe transfer is sent to your bank.

| Rule | Value |
|---|---|
| Minimum withdrawal | **$50.00** |
| Pending withdrawals | One at a time |
| Payout method | Bank account via Stripe Connect |
| What can be withdrawn | Earnings only. Funds you added yourself can be spent or gifted, but not withdrawn |

> You must finish Stripe onboarding before withdrawing. If a transfer fails, the amount is automatically refunded to your earnings.

## Promo codes

Promo codes are entered **on the asset page when you buy**, in the *Promo code* field next to the Buy button.

> ⚠️ A promo code is **not** free money and it does **not** lower the price you pay. It waives part of the platform's 20% fee (up to 20 percentage points), so **more of the sale goes to the creator**. The buyer always pays the asset's listed price.

## Vouchers

Vouchers are codes Renzora issues directly (events, giveaways, partnerships). There are two kinds:

| Voucher type | Effect |
|---|---|
| **Balance** | Adds a fixed amount straight to your balance |
| **Asset discount** | Gives a percentage off your next eligible purchase |

Vouchers can be limited per user and may have an expiry date.

## Gift cards

Send money to other people from the [Gifts page](/gifts):

- **Minimum gift: $1.00**, taken from your balance.
- Send **directly to a username**. The gift is redeemed and delivered instantly, and the recipient is notified.
- Or generate a **gift code** (`GIFT-XXXXXXXX`) to share however you like; the recipient redeems it on the same page.
- Unredeemed gift codes **expire after 90 days**.

## Donations

You can donate to support Renzora from the [Donate page](/donate):

- Signed in, donations come from your balance (**minimum $0.10**). Signed out, you can donate by card instead.
- Donations can include a message and may be anonymous.
- Total donations unlock **donor badges** at $10, $50, $100 and $500 (bronze → silver → gold → platinum).
- There's a public **donation leaderboard** (anonymous donors are hidden).

## Referrals

Every account has a referral link (`/register?ref=<code>`), shown on the [Wallet page](/wallet). Anyone who signs up through your link is permanently linked to you, and you earn **5% of every purchase they make**, paid into your earnings. The reward is capped by the platform's margin on each sale.

## Transaction history

The [Wallet page](/wallet) lists every movement of money, newest first, filterable by type. The transaction types you'll see:

| Type | Meaning |
|---|---|
| `topup` | Funds added by card via Stripe |
| `purchase` | An asset you bought |
| `earning` | Your share of one of your sales |
| `referral` | 5% reward from a referred user's purchase |
| `voucher_credit` | Funds added by redeeming a voucher |
| `gift_sent` / `gift_received` | A gift card you sent or received |
| `donation` | A donation you made to Renzora |
| `withdrawal` / `withdrawal_refund` | A payout to your bank (and a refund if it failed) |
| `refund` | An admin-issued refund (see below) |

## Refunds

> Funds you add with a card are **non-refundable except where required by law**.

Asset refunds are handled as **disputes**, not self-service. If an asset is non-functional or misrepresented, you can request a refund and the Renzora team reviews it. Approved refunds are deducted from the creator's balance and returned to you as a `refund` transaction.

## For developers

The renzora.com API still works in **credits**. Fields such as `price_credits` and `credit_balance`, and amounts sent to the payment endpoints, are whole credits (1 credit = $0.10). Divide by 10 for dollars.

## Related

- [Browsing & Installing](browsing): finding and buying assets
- [Publishing Assets](publishing): listing your own work to earn money
